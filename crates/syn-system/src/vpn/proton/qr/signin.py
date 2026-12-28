"""Вход в Proton VPN без пароля: код подтверждается на другом устройстве.

События — строками JSON в stdout: code, confirmed, done, expired, error.
Сессию сохраняет сама библиотека Proton, поэтому дальше её видит protonvpn.
"""
import asyncio
import json
import sys
import time

from proton.session.exceptions import (
    ProtonAPIError,
    ProtonAPIHumanVerificationNeeded,
    ProtonAPINotReachable,
)
from proton.vpn.core.api import ProtonVPNAPI
from proton.vpn.core.session_holder import ClientTypeMetadata
from proton.vpn.session import VPNSession
from proton.vpn.session.dataclasses import LoginResult

FORKS = "/auth/v4/sessions/forks"
CLIENT_ID = "linux-vpn-cli"
LIFETIME = 600
POLL = 3


def emit(event, **data):
    print(json.dumps({"event": event, **data}), flush=True)


async def wait_for_fork(session, selector, deadline):
    while time.monotonic() < deadline:
        await asyncio.sleep(POLL)
        try:
            await session.async_import_fork(selector)
            return True
        except KeyError:
            # Payload необязателен: ключи к этому моменту уже приняты.
            if session.authenticated:
                return True
            raise
        except ProtonAPIHumanVerificationNeeded:
            raise
        except ProtonAPINotReachable:
            continue
        except ProtonAPIError as error:
            # 422 — код ещё не подтверждён.
            if error.http_code != 422:
                raise
    return False


async def account_name(session):
    user = (await session.async_api_request("/core/v4/users", method="GET"))["User"]
    name = user.get("Name") or user.get("Email")
    if not name:
        raise RuntimeError("Proton did not return the account name")
    return name


async def main():
    api = ProtonVPNAPI(ClientTypeMetadata(type="cli"))
    if api.is_user_logged_in() and api.account_data is not None:
        emit("done")
        return

    holder = api._session_holder
    fork = holder._proton_sso.get_session(None, override_class=VPNSession)
    reply = await fork.async_api_request(FORKS, method="GET")
    deadline = time.monotonic() + LIFETIME
    emit("code", code=reply["UserCode"], client=CLIENT_ID, lifetime=LIFETIME)

    if not await wait_for_fork(fork, reply["Selector"], deadline):
        emit("expired")
        return
    emit("confirmed")

    session = fork
    try:
        name = await account_name(fork)
        session = holder.get_session_for(name)
        session.__setstate__({**fork.__getstate__(), "AccountName": name})
        result = await api._load_session_data(
            session, LoginResult(success=True, authenticated=True, twofa_required=False)
        )
        if not result.success:
            raise RuntimeError("Proton asks for a human verification, sign in with a password")
    except BaseException:
        # Полусобранная сессия не должна остаться ни в связке ключей, ни в аккаунте.
        await session.logout()
        raise
    emit("done")


try:
    asyncio.run(main())
except Exception as exc:  # pylint: disable=broad-except
    emit("error", message=getattr(exc, "message", None) or str(exc) or type(exc).__name__)
    sys.exit(1)
