//! Transparent `version.dll` proxy forwards for Wine/Windows `WINEDLLOVERRIDES="version=n,b"`.

#[cfg(target_os = "windows")]
mod win {
    use core::ffi::c_void;
    use std::sync::OnceLock;

    static REAL_VERSION: OnceLock<usize> = OnceLock::new();

    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> usize;
        fn GetProcAddress(h_module: usize, lp_proc_name: *const u8) -> usize;
    }

    fn real_version_dll() -> usize {
        *REAL_VERSION.get_or_init(|| unsafe {
            LoadLibraryA(b"C:\\Windows\\System32\\version.dll\0".as_ptr())
        })
    }

    unsafe fn resolve(name: &[u8]) -> usize {
        let h = real_version_dll();
        if h == 0 {
            0
        } else {
            GetProcAddress(h, name.as_ptr())
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoA(
        a: *const u8,
        b: u32,
        c: u32,
        d: *mut c_void,
    ) -> i32 {
        let p = resolve(b"GetFileVersionInfoA\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(*const u8, u32, u32, *mut c_void) -> i32 =
            core::mem::transmute(p);
        f(a, b, c, d)
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoW(
        a: *const u16,
        b: u32,
        c: u32,
        d: *mut c_void,
    ) -> i32 {
        let p = resolve(b"GetFileVersionInfoW\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(*const u16, u32, u32, *mut c_void) -> i32 =
            core::mem::transmute(p);
        f(a, b, c, d)
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoSizeA(a: *const u8, b: *mut u32) -> u32 {
        let p = resolve(b"GetFileVersionInfoSizeA\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(*const u8, *mut u32) -> u32 = core::mem::transmute(p);
        f(a, b)
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoSizeW(a: *const u16, b: *mut u32) -> u32 {
        let p = resolve(b"GetFileVersionInfoSizeW\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(*const u16, *mut u32) -> u32 = core::mem::transmute(p);
        f(a, b)
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoExA(
        flags: u32,
        a: *const u8,
        b: u32,
        c: u32,
        d: *mut c_void,
    ) -> i32 {
        let p = resolve(b"GetFileVersionInfoExA\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(u32, *const u8, u32, u32, *mut c_void) -> i32 =
            core::mem::transmute(p);
        f(flags, a, b, c, d)
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoExW(
        flags: u32,
        a: *const u16,
        b: u32,
        c: u32,
        d: *mut c_void,
    ) -> i32 {
        let p = resolve(b"GetFileVersionInfoExW\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(u32, *const u16, u32, u32, *mut c_void) -> i32 =
            core::mem::transmute(p);
        f(flags, a, b, c, d)
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoSizeExA(
        flags: u32,
        a: *const u8,
        b: *mut u32,
    ) -> u32 {
        let p = resolve(b"GetFileVersionInfoSizeExA\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(u32, *const u8, *mut u32) -> u32 = core::mem::transmute(p);
        f(flags, a, b)
    }

    #[no_mangle]
    pub unsafe extern "system" fn GetFileVersionInfoSizeExW(
        flags: u32,
        a: *const u16,
        b: *mut u32,
    ) -> u32 {
        let p = resolve(b"GetFileVersionInfoSizeExW\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(u32, *const u16, *mut u32) -> u32 = core::mem::transmute(p);
        f(flags, a, b)
    }

    #[no_mangle]
    pub unsafe extern "system" fn VerQueryValueA(
        block: *const c_void,
        sub: *const u8,
        buf: *mut *mut c_void,
        len: *mut u32,
    ) -> i32 {
        let p = resolve(b"VerQueryValueA\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(*const c_void, *const u8, *mut *mut c_void, *mut u32) -> i32 =
            core::mem::transmute(p);
        f(block, sub, buf, len)
    }

    #[no_mangle]
    pub unsafe extern "system" fn VerQueryValueW(
        block: *const c_void,
        sub: *const u16,
        buf: *mut *mut c_void,
        len: *mut u32,
    ) -> i32 {
        let p = resolve(b"VerQueryValueW\0");
        if p == 0 {
            return 0;
        }
        let f: extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> i32 =
            core::mem::transmute(p);
        f(block, sub, buf, len)
    }
}
