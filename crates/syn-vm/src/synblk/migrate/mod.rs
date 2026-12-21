use std::time::Duration;

use anyhow::{Context, Result, bail};
use syngui::t;

use crate::model::{self, DiskBus, Firmware, OsKind, Vm};
use crate::{agent, cli, guesttools, qemu, qga, qmp, snapshot, synblk};

pub struct MigrateOpts {
    pub snapshot: bool,
    pub skip_driver_install: bool,
    pub boot_timeout: Duration,
}

impl Default for MigrateOpts {
    fn default() -> Self {
        Self {
            snapshot: false,
            skip_driver_install: false,
            boot_timeout: Duration::from_secs(120),
        }
    }
}

fn ps(vm: &Vm, script: &str, timeout: Duration) -> Result<(i32, String)> {
    let argv = vec![
        "powershell.exe".to_string(),
        "-NoProfile".into(),
        "-ExecutionPolicy".into(),
        "Bypass".into(),
        "-Command".into(),
        script.into(),
    ];
    let r = qga::exec(vm, &argv, None, &[], timeout)?;
    let mut out = String::from_utf8_lossy(&qga::decode_output(vm, r.stdout)).trim().to_string();
    let err = String::from_utf8_lossy(&qga::decode_output(vm, r.stderr)).trim().to_string();
    if !err.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&err);
    }
    Ok((r.code, out))
}

fn install_syn_blk_win7(vm: &Vm, step: &dyn Fn(String)) -> Result<()> {
    let dir = guesttools::blk_dir_for(true).context(t!(
        "Нет драйвера syn-blk.sys для Windows 7 (выполните tools/build-blk-win7.sh в syn-virt)"
    ))?;
    step(t!("Копирование драйвера syn-blk (Windows 7) в гостя…"));
    let (c, out) = ps(
        vm,
        r"New-Item -ItemType Directory -Force C:\Windows\Temp\syn-blk-drv | Out-Null; Remove-Item C:\Windows\Temp\syn-blk-drv\* -Force -EA 0",
        Duration::from_secs(30),
    )?;
    if c != 0 {
        bail!("{}", t!("не удалось подготовить каталог драйвера в госте: {out}", out = out));
    }
    for name in ["syn-blk.inf", "syn-blk.sys", "syn-blk.cat", "syn-test.cer"] {
        let src = dir.join(name);
        if !src.is_file() {
            bail!("{}", t!("в пакете драйвера нет {f}", f = src.display()));
        }
        qga::push(vm, &src, &format!(r"C:\Windows\Temp\syn-blk-drv\{name}"))?;
    }
    step(t!("Установка syn-blk.sys для Windows 7 и включение загрузочного старта (start=0)…"));
    let script = r#"
$ErrorActionPreference = 'Stop'
$Drv = 'C:\Windows\Temp\syn-blk-drv'
certutil -addstore -f Root (Join-Path $Drv 'syn-test.cer') | Out-Null
if ($LASTEXITCODE -ne 0) { Write-Error "certutil Root: код $LASTEXITCODE"; exit 2 }
certutil -addstore -f TrustedPublisher (Join-Path $Drv 'syn-test.cer') | Out-Null
if ($LASTEXITCODE -ne 0) { Write-Error "certutil TrustedPublisher: код $LASTEXITCODE"; exit 2 }
$bcd = (bcdedit /enum '{current}') -join "`n"
if ($bcd -notmatch 'testsigning\s+(Yes|Да)') {
    bcdedit /set testsigning on | Out-Null
    if ($LASTEXITCODE -ne 0) { Write-Error "bcdedit /set testsigning on: код $LASTEXITCODE"; exit 3 }
}
$pnpOut = cmd /c ('pnputil -a "' + (Join-Path $Drv 'syn-blk.inf') + '"') 2>&1 | Out-String
$pnp = $LASTEXITCODE
if ($pnp -ne 0 -and $pnp -ne 3010) { Write-Error "pnputil код ${pnp}: $pnpOut"; exit 5 }
Copy-Item -Force (Join-Path $Drv 'syn-blk.sys') 'C:\Windows\System32\drivers\syn-blk.sys'
$svc = Get-Service syn-blk -EA 0
if (-not $svc) {
    sc.exe create syn-blk binPath= 'System32\drivers\syn-blk.sys' type= kernel start= boot group= 'SCSI miniport' | Out-Null
} else {
    sc.exe config syn-blk binPath= 'System32\drivers\syn-blk.sys' start= boot group= 'SCSI miniport' | Out-Null
}
reg add 'HKLM\SYSTEM\CurrentControlSet\Services\syn-blk\Parameters\PnpInterface' /v 5 /t REG_DWORD /d 1 /f | Out-Null
reg add 'HKLM\SYSTEM\CurrentControlSet\Services\syn-blk\Parameters' /v BusType /t REG_DWORD /d 10 /f | Out-Null
reg add 'HKLM\SYSTEM\CurrentControlSet\Control\CriticalDeviceDatabase\pci#ven_1b36&dev_f00e' /v Service /t REG_SZ /d syn-blk /f | Out-Null
reg add 'HKLM\SYSTEM\CurrentControlSet\Control\CriticalDeviceDatabase\pci#ven_1b36&dev_f00e' /v ClassGUID /t REG_SZ /d '{4D36E97B-E325-11CE-BFC1-08002BE10318}' /f | Out-Null
reg add 'HKLM\SYSTEM\CurrentControlSet\Control\CriticalDeviceDatabase\pci#ven_1b36&dev_f00e&subsys_00021b36' /v Service /t REG_SZ /d syn-blk /f | Out-Null
reg add 'HKLM\SYSTEM\CurrentControlSet\Control\CriticalDeviceDatabase\pci#ven_1b36&dev_f00e&subsys_00021b36' /v ClassGUID /t REG_SZ /d '{4D36E97B-E325-11CE-BFC1-08002BE10318}' /f | Out-Null
$qc = (sc.exe qc syn-blk 2>&1 | Out-String)
if ($LASTEXITCODE -ne 0 -or ($qc -notmatch 'BOOT_START' -and $qc -notmatch 'START_TYPE\s*:\s*0')) {
    Write-Error "служба syn-blk не в режиме BOOT_START: $qc"
    exit 6
}
Write-Output 'SYN_BLK_DRIVER_OK'
"#;
    let (code, out) = ps(vm, script, Duration::from_secs(120))?;
    if code != 0 || !out.contains("SYN_BLK_DRIVER_OK") {
        bail!("{}", t!("не удалось установить драйвер syn-blk (код {code}): {out}", code = code, out = out));
    }
    Ok(())
}

fn install_syn_blk_driver(vm: &Vm, step: &dyn Fn(String)) -> Result<()> {
    if vm.os == OsKind::Windows7 {
        return install_syn_blk_win7(vm, step);
    }
    let dir = guesttools::blk_dir_for(false).context(t!(
        "Нет драйвера syn-blk.sys (выполните tools/make-guest-tools.sh в syn-virt или проверьте /usr/share/syn-virt/guest-tools/win10/syn-blk)"
    ))?;
    step(t!("Копирование драйвера syn-blk в гостя…"));
    let (c, out) = ps(
        vm,
        r"New-Item -ItemType Directory -Force C:\Windows\Temp\syn-blk-drv | Out-Null; Remove-Item C:\Windows\Temp\syn-blk-drv\* -Force -EA 0",
        Duration::from_secs(30),
    )?;
    if c != 0 {
        bail!("{}", t!("не удалось подготовить каталог драйвера в госте: {out}", out = out));
    }
    for name in ["syn-blk.inf", "syn-blk.sys", "syn-virt-test.cer"] {
        let src = dir.join(name);
        if !src.is_file() {
            bail!("{}", t!("в пакете драйвера нет {f}", f = src.display()));
        }
        qga::push(vm, &src, &format!(r"C:\Windows\Temp\syn-blk-drv\{name}"))?;
    }
    step(t!("Установка syn-blk.sys и включение загрузочного старта (start=0)…"));
    let script = r#"
$ErrorActionPreference = 'Stop'
$sb = $false
try { $sb = [bool](Confirm-SecureBootUEFI -EA Stop) } catch { $sb = $false }
if ($sb) { Write-Error 'Включён Secure Boot: драйвер syn-blk с тестовой подписью не загрузится.'; exit 2 }
$Drv = 'C:\Windows\Temp\syn-blk-drv'
$Data = Join-Path $env:ProgramData 'syn-vm'
New-Item -ItemType Directory -Force $Data | Out-Null
$cerDev = Join-Path $Drv 'syn-virt-test.cer'
Import-Certificate -FilePath $cerDev -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
Import-Certificate -FilePath $cerDev -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
$bcd = (bcdedit /enum '{current}') -join "`n"
if ($bcd -notmatch 'testsigning\s+(Yes|Да)') {
    bcdedit /set testsigning on | Out-Null
    if ($LASTEXITCODE -ne 0) { Write-Error "bcdedit /set testsigning on: код $LASTEXITCODE"; exit 3 }
}
$subj = 'CN=syn-vm local driver signing'
$cert = Get-ChildItem Cert:\LocalMachine\My | Where-Object { $_.Subject -eq $subj -and $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date).AddDays(30) } | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subj -CertStoreLocation Cert:\LocalMachine\My -KeyExportPolicy NonExportable -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears(20)
}
$cer = Join-Path $Data 'local-signing.cer'
Export-Certificate -Cert $cert -FilePath $cer | Out-Null
Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
$cat = Join-Path $Drv 'syn-blk.cat'
Remove-Item -Force -EA 0 $cat
New-FileCatalog -Path $Drv -CatalogFilePath $cat -CatalogVersion 2.0 | Out-Null
$sig = Set-AuthenticodeSignature -FilePath $cat -Certificate $cert -HashAlgorithm SHA256
if ($sig.Status -ne 'Valid') { Write-Error "подпись каталога: $($sig.Status)"; exit 4 }
$pnpOut = cmd /c ('chcp 65001 >nul & pnputil /add-driver "' + (Join-Path $Drv 'syn-blk.inf') + '" /install') 2>&1 | Out-String
$pnp = $LASTEXITCODE
if ($pnp -ne 0 -and $pnp -ne 3010 -and $pnp -ne 259) { Write-Error "pnputil код ${pnp}: $pnpOut"; exit 5 }
$sysDst = 'C:\Windows\System32\drivers\syn-blk.sys'
if (-not (Test-Path $sysDst)) {
    Copy-Item -Force (Join-Path $Drv 'syn-blk.sys') $sysDst
}
$svc = Get-Service syn-blk -EA 0
if (-not $svc) {
    sc.exe create syn-blk binPath= 'System32\drivers\syn-blk.sys' type= kernel start= boot group= 'SCSI miniport' | Out-Null
} else {
    sc.exe config syn-blk start= boot | Out-Null
}
$qc = (sc.exe qc syn-blk 2>&1 | Out-String)
if ($LASTEXITCODE -ne 0 -or ($qc -notmatch 'BOOT_START' -and $qc -notmatch 'START_TYPE\s*:\s*0')) {
    Write-Error "служба syn-blk не в режиме BOOT_START: $qc"
    exit 6
}
Write-Output 'SYN_BLK_DRIVER_OK'
"#;
    let (code, out) = ps(vm, script, Duration::from_secs(120))?;
    if code != 0 || !out.contains("SYN_BLK_DRIVER_OK") {
        bail!("{}", t!("не удалось установить драйвер syn-blk (код {code}): {out}", code = code, out = out));
    }
    Ok(())
}

fn verify_disk_after_boot(vm: &Vm, disk_idx: usize, target: DiskBus) -> Result<String> {
    if !vm.os.is_windows() {
        return Ok(t!("агент отвечает"));
    }
    let script = concat!(
        "if (Get-Command Get-Disk -EA 0) { ",
        "Get-Disk -EA 0 | Sort-Object Number | ForEach-Object { \"$($_.Number)|$($_.FriendlyName)|$($_.BusType)\" } ",
        "} else { ",
        "Get-WmiObject Win32_DiskDrive | Sort-Object Index | ForEach-Object { ",
        "$m = if ($_.Model) { $_.Model } elseif ($_.Caption) { $_.Caption } else { $_.PNPDeviceID }; ",
        "\"$($_.Index)|$m|$($_.InterfaceType)|$($_.PNPDeviceID)\" } ",
        "}"
    );
    let is_syn_blk = |l: &str| {
        let u = l.to_ascii_uppercase();
        u.contains("SYN SYN-BLK DISK") || u.contains("PROD_SYN-BLK_DISK")
    };
    let mut last_lines: Vec<String> = Vec::new();
    for attempt in 0..10 {
        let (code, out) = ps(vm, script, Duration::from_secs(30))?;
        if code != 0 {
            if attempt < 9 {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            bail!("{}", t!("не удалось проверить диски в госте: {out}", out = out));
        }
        let lines: Vec<String> = out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        if target == DiskBus::SynBlk {
            if lines.iter().any(|l| is_syn_blk(l)) {
                return Ok(lines.join("; "));
            }
        } else if target == DiskBus::Sata {
            let still_syn = lines
                .iter()
                .find(|l| l.starts_with(&format!("{disk_idx}|")))
                .is_some_and(|l| is_syn_blk(l));
            if !lines.is_empty() && !still_syn {
                return Ok(lines.join("; "));
            }
        } else {
            return Ok(lines.join("; "));
        }
        last_lines = lines;
        std::thread::sleep(Duration::from_secs(1));
    }
    if target == DiskBus::SynBlk {
        bail!("{}", t!("диск «SYN syn-blk disk» не найден в госте (диски: {d})", d = last_lines.join("; ")));
    }
    bail!("{}", t!("диск {i} остался на syn-blk: {l}", i = disk_idx, l = last_lines.join("; ")));
}

fn apply_bus(vm: &mut Vm, disk_idx: usize, target: DiskBus) {
    if vm.disks.len() <= 1 {
        vm.disk_bus = target;
        if let Some(d) = vm.disks.get_mut(disk_idx) {
            d.bus = None;
        }
    } else {
        vm.disks[disk_idx].bus = if target == vm.disk_bus { None } else { Some(target) };
    }
}

fn wait_fully_stopped(vm: &Vm, timeout: Duration) {
    let deadline = std::time::Instant::now() + timeout;
    while qemu::pid(vm).is_some() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    synblk::stop_all(vm);
}

pub fn migrate_disk(vm: &Vm, disk_idx: usize, target: DiskBus, opts: MigrateOpts, step: &dyn Fn(String)) -> Result<String> {
    if disk_idx >= vm.disks.len() {
        bail!("{}", t!("у «{name}» нет диска #{i} (всего дисков: {n})", name = vm.name, i = disk_idx, n = vm.disks.len()));
    }
    let cur = vm.effective_disk_bus(disk_idx);
    if cur == target {
        return Ok(t!("Диск #{i} уже подключён по шине {bus}", i = disk_idx, bus = target.short()));
    }
    if target == DiskBus::SynBlk {
        if synblk::bin().is_none() {
            bail!("{}", t!("Нет сервера диска syn-blk (/usr/bin/syn-blk, /usr/lib/syn-blk или ~/.local/bin/syn-blk)"));
        }
        if vm.firmware == Firmware::UefiSecure {
            bail!("{}", t!("Для syn-blk нужно выключить Secure Boot: выберите BIOS или UEFI без Secure Boot (драйвер с тестовой подписью)"));
        }
        if vm.firmware == Firmware::Bios && !synblk::has_bios_rom() {
            bail!("{}", t!("Для загрузки BIOS с syn-blk нужно ПЗУ syn-blk-bios.bin (выполните tools/build-blk-bios.sh)"));
        }
    }
    if qemu::pid(vm).is_none() {
        bail!("{}", t!("«{name}» не запущена — запустите машину, чтобы агент смог подготовить драйвер перед переводом", name = vm.name));
    }
    let launched = qemu::launched(vm).unwrap_or_else(|| vm.clone());
    if !qga::ping(&launched) {
        bail!("{}", t!("Гостевой агент «{name}» не отвечает — перевод диска требует живого агента", name = vm.name));
    }

    if target == DiskBus::SynBlk && !opts.skip_driver_install && vm.os.is_windows() {
        install_syn_blk_driver(&launched, step)?;
    }

    step(t!("Штатное выключение гостя…"));
    cli::stop(&launched, Duration::from_secs(120), false)?;
    wait_fully_stopped(&launched, Duration::from_secs(15));

    let mut snap_note = String::new();
    if opts.snapshot {
        let snap_name = format!("pre-{}-{}", target.short(), model::now());
        step(t!("Создание офлайн-снимка «{n}»…", n = snap_name));
        snapshot::apply(vm, false, "create", &snap_name)?;
        snap_note = format!(" ({})", t!("снимок «{n}»", n = snap_name));
    }

    let old_vm_bus = vm.disk_bus;
    let old_disk_bus = vm.disks[disk_idx].bus;
    let mut next = vm.clone();
    apply_bus(&mut next, disk_idx, target);
    next.save()?;

    step(t!("Запуск машины на шине {bus}…", bus = target.short()));
    let attempt = (|| -> Result<String> {
        cli::start(&next)?;
        step(t!("Ожидание загрузки гостя ({s} с)…", s = opts.boot_timeout.as_secs()));
        agent::wait_boot(&next, false, opts.boot_timeout)?;
        step(t!("Проверка диска в госте…"));
        verify_disk_after_boot(&next, disk_idx, target)
    })();

    match attempt {
        Ok(disks_info) => Ok(t!(
            "Диск #{i} переведён на {bus}{snap}: {info}",
            i = disk_idx,
            bus = target.short(),
            snap = snap_note,
            info = disks_info
        )),
        Err(err) => {
            step(t!("Загрузка не удалась — откат на {bus}…", bus = cur.short()));
            if qmp::quit(&next).is_err() {
                qemu::kill(&next);
            }
            wait_fully_stopped(&next, Duration::from_secs(15));
            let mut restored = next;
            restored.disk_bus = old_vm_bus;
            restored.disks[disk_idx].bus = old_disk_bus;
            restored.save()?;
            let rollback = (|| -> Result<()> {
                cli::start(&restored)?;
                agent::wait_boot(&restored, false, Duration::from_secs(180))
            })();
            let err_s = format!("{err:#}");
            match rollback {
                Ok(()) => bail!(
                    "{}",
                    t!(
                        "Перевод диска #{i} на {bus} не удался ({err}); выполнен откат на {old}, машина снова загрузилась",
                        i = disk_idx,
                        bus = target.short(),
                        err = err_s,
                        old = cur.short()
                    )
                ),
                Err(re) => bail!(
                    "{}",
                    t!(
                        "Перевод диска #{i} на {bus} не удался ({err}); шина возвращена на {old}, но повторный запуск завершился ошибкой ({re})",
                        i = disk_idx,
                        bus = target.short(),
                        err = err_s,
                        old = cur.short(),
                        re = format!("{re:#}")
                    )
                ),
            }
        }
    }
}
