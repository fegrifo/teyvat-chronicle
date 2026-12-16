//! Transparent `Astrolabe.dll` proxy forwards to `Astrolabe_chain.dll` / `Astrolabe_orig.dll`.
//!
//! Using `global_asm!` jump thunks preserves all Win64 integer/float/stack arguments
//! and return values without needing per-function prototypes.

#[cfg(target_os = "windows")]
mod win {
    use core::arch::global_asm;

    const ASTROLABE_EXPORTS: [&[u8]; 47] = [
        b"Astrolabe_AddDetectionThread\0",
        b"Astrolabe_BuriedReport\0",
        b"Astrolabe_CrashReport\0",
        b"Astrolabe_CrashReportSetCustomData\0",
        b"Astrolabe_DisableBuried\0",
        b"Astrolabe_EnableAreaSensitive\0",
        b"Astrolabe_EnableHttpProxy\0",
        b"Astrolabe_GameLogReport\0",
        b"Astrolabe_GetCurrentTime\0",
        b"Astrolabe_GetLocalTime\0",
        b"Astrolabe_GetOccurTime\0",
        b"Astrolabe_Init\0",
        b"Astrolabe_InstallCrashReport\0",
        b"Astrolabe_InstallGameLog\0",
        b"Astrolabe_InstallHang\0",
        b"Astrolabe_InstallLogPlugin\0",
        b"Astrolabe_InstallMemMonitor\0",
        b"Astrolabe_InstallReplay\0",
        b"Astrolabe_IsLastLaunchCrashed\0",
        b"Astrolabe_LogPluginClose\0",
        b"Astrolabe_LogPluginDisableCallback\0",
        b"Astrolabe_LogPluginFlush\0",
        b"Astrolabe_LogPluginSetUploadConfig\0",
        b"Astrolabe_LogPluginSetUploadSeperateConfig\0",
        b"Astrolabe_LogPluginUpload\0",
        b"Astrolabe_LogPluginUploadWithAttachment\0",
        b"Astrolabe_LogPluginWrite\0",
        b"Astrolabe_OnHang\0",
        b"Astrolabe_RemoveDetectionThread\0",
        b"Astrolabe_ReplayFightingReport\0",
        b"Astrolabe_ReplayReport\0",
        b"Astrolabe_SendHeartBeat\0",
        b"Astrolabe_SetConfig\0",
        b"Astrolabe_SetCustomData\0",
        b"Astrolabe_SetFtcSwitch\0",
        b"Astrolabe_SetJavaVM\0",
        b"Astrolabe_SetLrsag\0",
        b"Astrolabe_SetNetworkStateFunction\0",
        b"Astrolabe_SetReportEnv\0",
        b"Astrolabe_SetWindowThreadId\0",
        b"Astrolabe_Start\0",
        b"Astrolabe_StartAcc\0",
        b"Astrolabe_StartReport\0",
        b"Astrolabe_StartWithoutReport\0",
        b"Astrolabe_StartWithoutReportAndTime\0",
        b"Astrolabe_TimeDestroy\0",
        b"Astrolabe_UploadFileByChunks\0",
    ];

    #[no_mangle]
    pub static mut ASTROLABE_PTRS: [usize; 47] = [0; 47];

    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> usize;
        fn GetProcAddress(h_module: usize, lp_proc_name: *const u8) -> usize;
    }

    pub unsafe fn init_astrolabe_chain() -> bool {
        let mut h = LoadLibraryA(b"GenshinImpact_Data\\Plugins\\Astrolabe_chain.dll\0".as_ptr());
        if h == 0 {
            h = LoadLibraryA(b"Astrolabe_orig.dll\0".as_ptr());
        }
        if h == 0 {
            return false;
        }
        for (i, name) in ASTROLABE_EXPORTS.iter().enumerate() {
            ASTROLABE_PTRS[i] = GetProcAddress(h, name.as_ptr());
        }
        true
    }

    global_asm!(
        ".macro astrolabe_fwd name, idx",
        ".globl \\name",
        "\\name:",
        "    mov rax, qword ptr [rip + ASTROLABE_PTRS + (\\idx * 8)]",
        "    test rax, rax",
        "    jz 99f",
        "    jmp rax",
        "99:",
        "    xor eax, eax",
        "    ret",
        ".endm",
        "astrolabe_fwd Astrolabe_AddDetectionThread, 0",
        "astrolabe_fwd Astrolabe_BuriedReport, 1",
        "astrolabe_fwd Astrolabe_CrashReport, 2",
        "astrolabe_fwd Astrolabe_CrashReportSetCustomData, 3",
        "astrolabe_fwd Astrolabe_DisableBuried, 4",
        "astrolabe_fwd Astrolabe_EnableAreaSensitive, 5",
        "astrolabe_fwd Astrolabe_EnableHttpProxy, 6",
        "astrolabe_fwd Astrolabe_GameLogReport, 7",
        "astrolabe_fwd Astrolabe_GetCurrentTime, 8",
        "astrolabe_fwd Astrolabe_GetLocalTime, 9",
        "astrolabe_fwd Astrolabe_GetOccurTime, 10",
        "astrolabe_fwd Astrolabe_Init, 11",
        "astrolabe_fwd Astrolabe_InstallCrashReport, 12",
        "astrolabe_fwd Astrolabe_InstallGameLog, 13",
        "astrolabe_fwd Astrolabe_InstallHang, 14",
        "astrolabe_fwd Astrolabe_InstallLogPlugin, 15",
        "astrolabe_fwd Astrolabe_InstallMemMonitor, 16",
        "astrolabe_fwd Astrolabe_InstallReplay, 17",
        "astrolabe_fwd Astrolabe_IsLastLaunchCrashed, 18",
        "astrolabe_fwd Astrolabe_LogPluginClose, 19",
        "astrolabe_fwd Astrolabe_LogPluginDisableCallback, 20",
        "astrolabe_fwd Astrolabe_LogPluginFlush, 21",
        "astrolabe_fwd Astrolabe_LogPluginSetUploadConfig, 22",
        "astrolabe_fwd Astrolabe_LogPluginSetUploadSeperateConfig, 23",
        "astrolabe_fwd Astrolabe_LogPluginUpload, 24",
        "astrolabe_fwd Astrolabe_LogPluginUploadWithAttachment, 25",
        "astrolabe_fwd Astrolabe_LogPluginWrite, 26",
        "astrolabe_fwd Astrolabe_OnHang, 27",
        "astrolabe_fwd Astrolabe_RemoveDetectionThread, 28",
        "astrolabe_fwd Astrolabe_ReplayFightingReport, 29",
        "astrolabe_fwd Astrolabe_ReplayReport, 30",
        "astrolabe_fwd Astrolabe_SendHeartBeat, 31",
        "astrolabe_fwd Astrolabe_SetConfig, 32",
        "astrolabe_fwd Astrolabe_SetCustomData, 33",
        "astrolabe_fwd Astrolabe_SetFtcSwitch, 34",
        "astrolabe_fwd Astrolabe_SetJavaVM, 35",
        "astrolabe_fwd Astrolabe_SetLrsag, 36",
        "astrolabe_fwd Astrolabe_SetNetworkStateFunction, 37",
        "astrolabe_fwd Astrolabe_SetReportEnv, 38",
        "astrolabe_fwd Astrolabe_SetWindowThreadId, 39",
        "astrolabe_fwd Astrolabe_Start, 40",
        "astrolabe_fwd Astrolabe_StartAcc, 41",
        "astrolabe_fwd Astrolabe_StartReport, 42",
        "astrolabe_fwd Astrolabe_StartWithoutReport, 43",
        "astrolabe_fwd Astrolabe_StartWithoutReportAndTime, 44",
        "astrolabe_fwd Astrolabe_TimeDestroy, 45",
        "astrolabe_fwd Astrolabe_UploadFileByChunks, 46",
    );
}

#[cfg(target_os = "windows")]
pub use win::init_astrolabe_chain;
