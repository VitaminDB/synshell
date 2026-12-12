// Native WINMM proxy for loading the capture DLL into a game without OptiScaler.
//
// WWM imports only timeBeginPeriod/timeEndPeriod from WINMM, and WWM's own Streamline plugins
// import the same two. Stubbing them is enough to let the game start with our proxy in place.
// Launch option: WINEDLLOVERRIDES=winmm=n,b VKLayer_DLSS5=1 %command%
// Place this DLL next to the game's executable (rename output to winmm.dll).
#define CAPTURE_NO_DLLMAIN
#include "capture.cpp"

// All WINMM entry points the game and its plugins import are forwarded to the
// real Wine winmm.dll (deployed beside this proxy as winmm_orig.dll) through
// winmm_proxy.def. Stubbing only the two timing calls used to fail at load
// time with "joyGetNumDevs not found" as soon as another module imported a
// different WINMM function.

BOOL APIENTRY DllMain(HMODULE h, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(h);
        StartCapture();
    }
    return TRUE;
}

// WINMM stubs. Wine's loader deadlocks when a proxy's forwarded imports force
// another DLL to load during import fixup, so every symbol is resolved locally.
// x64 uses one register calling convention, so a no-argument function can stand
// in for any WINMM export; callers that need a result get a benign value.
extern "C" UINT_PTR StubGeneric() { return 0; }
extern "C" UINT_PTR StubOpen() { return 3; }  // MMSYSERR_NOTENABLED
extern "C" UINT_PTR StubTimeGetTime() { return static_cast<UINT_PTR>(GetTickCount64()); }
