pub mod astrolabe_proxy;
pub mod bridge;
pub mod hook;
pub mod logger;
pub mod pe_scanner;
pub mod version_proxy;

use core::ffi::c_char;
use std::ffi::CStr;
use std::path::PathBuf;

use bridge::{NativeWorldBridge, GLOBAL_BRIDGE};
use teyvat_core::Vec3;

#[no_mangle]
pub extern "C" fn teyvat_bridge_version() -> u32 {
    0x0007_0200
}

/// Initialize the in-process `NativeWorldBridge` with local `resources` and optional SQLite WAL path.
///
/// # Safety
/// `resources_dir` must be a valid NUL-terminated UTF-8 string (or null).
#[no_mangle]
pub unsafe extern "C" fn teyvat_bridge_init(
    resources_dir: *const c_char,
    db_path: *const c_char,
) -> i32 {
    logger::init_async_logger("native_bridge.log");
    let res_path = if resources_dir.is_null() {
        PathBuf::from(".")
    } else {
        PathBuf::from(CStr::from_ptr(resources_dir).to_string_lossy().as_ref())
    };
    let db = if db_path.is_null() {
        None
    } else {
        Some(PathBuf::from(
            CStr::from_ptr(db_path).to_string_lossy().as_ref(),
        ))
    };
    #[allow(unused_mut)]
    let mut inst = NativeWorldBridge::new(&res_path, db.as_deref());
    #[cfg(target_os = "windows")]
    {
        let (mod_base, sections) = pe_scanner::win32::discover_main_sections();
        logger::log_async(format!(
            "[native-bridge] module_base=0x{mod_base:x} sections={}",
            sections.len()
        ));
        for sec in &sections {
            logger::log_async(format!(
                "[native-bridge] section {} base=0x{:x} size=0x{:x} exec={}",
                sec.name, sec.base, sec.size, sec.executable
            ));
        }
        if let Some(il2cpp) = sections.iter().find(|s| s.name == "il2cpp") {
            inst.il2cpp_section_range = Some((il2cpp.base, il2cpp.base + il2cpp.size));
        }
    }
    if let Ok(mut guard) = GLOBAL_BRIDGE.lock() {
        *guard = Some(inst);
        0
    } else {
        -1
    }
}

#[no_mangle]
pub extern "C" fn teyvat_bridge_spawn_monster(
    entity_id: u32,
    monster_id: u32,
    group_id: u32,
    config_id: u32,
    level: u32,
    x: f32,
    y: f32,
    z: f32,
) -> f32 {
    let Ok(mut guard) = GLOBAL_BRIDGE.lock() else {
        return -1.0;
    };
    let Some(b) = guard.as_mut() else {
        return -1.0;
    };
    b.spawn_monster(
        entity_id,
        monster_id,
        group_id,
        config_id,
        level,
        Vec3::new(x, y, z),
    )
    .max_hp
}

/// Apply a direct player hit against `target_eid`; returns remaining HP (`< 0.0` on error).
#[no_mangle]
pub extern "C" fn teyvat_bridge_apply_hit(
    attacker_eid: u32,
    target_eid: u32,
    combo_idx: u32,
) -> f32 {
    let Ok(mut guard) = GLOBAL_BRIDGE.lock() else {
        return -1.0;
    };
    let Some(b) = guard.as_mut() else {
        return -1.0;
    };
    let res = b
        .on_native_player_hit(attacker_eid, target_eid, combo_idx as usize)
        .map(|(r, _)| r.cur_hp)
        .unwrap_or(-1.0);
    if res >= 0.0 {
        logger::log_async(format!(
            "[native-bridge] hit attacker=0x{attacker_eid:08x} target=0x{target_eid:08x} hp={res:.1}"
        ));
    }
    res
}

/// Evaluate fall impact damage on active avatar; returns remaining HP (`< 0.0` if no damage).
#[no_mangle]
pub extern "C" fn teyvat_bridge_check_fall(drop_height_m: f32) -> f32 {
    let Ok(mut guard) = GLOBAL_BRIDGE.lock() else {
        return -1.0;
    };
    let Some(b) = guard.as_mut() else {
        return -1.0;
    };
    b.on_native_fall_impact(drop_height_m)
        .map(|res| {
            logger::log_async(format!(
                "[native-bridge] fall height={drop_height_m:.1}m hp={:.1}/{:.1} died={}",
                res.new_hp, res.max_hp, res.died
            ));
            res.new_hp
        })
        .unwrap_or(-1.0)
}

#[no_mangle]
pub extern "C" fn teyvat_bridge_shutdown() {
    logger::log_async("[native-bridge] shutdown");
    if let Ok(mut guard) = GLOBAL_BRIDGE.lock() {
        *guard = None;
    }
}

#[cfg(target_os = "windows")]
mod win_entry {
    use super::*;
    use core::ffi::c_void;

    const DLL_PROCESS_ATTACH: u32 = 1;
    const DLL_PROCESS_DETACH: u32 = 0;

    static ORIG_PEEK_MESSAGE_W: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static ORIG_DISPATCH_MESSAGE_W: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static ORIG_QPC: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static OBSERVER_TRAMPOLINE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static OBSERVER_HITS: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    static CLUSTER_TRAMPOLINE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static CLUSTER_HITS: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    static INNER_TRAMPOLINE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static INNER_HITS: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    static CAPTURED_KLASS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static DID_MAIN_THREAD_CLASS_PROBE: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static METADATA_READY: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static IL2CPP_BASE_ATOMIC: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0x146d2_b000);
    static IL2CPP_SIZE_ATOMIC: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0x136d_4af0);
    static MAIN_TID: std::sync::atomic::AtomicU32 =
        std::sync::atomic::AtomicU32::new(0);
    static LAST_FRAME_MS: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    static LOGGED_TICKS: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    static LOGGED_STEP_ENTER: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static LOGGED_PEEK_TID: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static LOGGED_QPC_TID: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static SET_TEXT_TRAMPOLINE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static SET_TEXT_HITS: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    static GAMEPLAY_ORIGS: [std::sync::atomic::AtomicUsize; 4] = [
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
    ];
    static GAMEPLAY_HITS: [std::sync::atomic::AtomicU64; 4] = [
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
        std::sync::atomic::AtomicU64::new(0),
    ];
    const GAMEPLAY_SLOT_LABELS: [&str; 4] = [
        "MonoCombatBars",
        "CombatSyncTask",
        "VCAvatarModel",
        "SceneManager",
    ];
    const MAX_PROBE_SLOTS: usize = 32;
    static PROBE_ORIGS: [std::sync::atomic::AtomicUsize; MAX_PROBE_SLOTS] = [
        const { std::sync::atomic::AtomicUsize::new(0) }; MAX_PROBE_SLOTS
    ];
    static PROBE_FIRED: [std::sync::atomic::AtomicBool; MAX_PROBE_SLOTS] = [
        const { std::sync::atomic::AtomicBool::new(false) }; MAX_PROBE_SLOTS
    ];
    static PROBE_LABELS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    static ASM_CSHARP_SEEN: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashSet<String>>,
    > = std::sync::OnceLock::new();

    extern "system" {
        fn DisableThreadLibraryCalls(h_lib_module: usize) -> i32;
        fn GetTickCount64() -> u64;
        fn GetCurrentThreadId() -> u32;
        fn GetEnvironmentVariableA(lp_name: *const u8, lp_buffer: *mut u8, n_size: u32) -> u32;
        fn SetEnvironmentVariableA(lp_name: *const u8, lp_value: *const u8) -> i32;
        fn CreateThread(
            lp_thread_attributes: *mut c_void,
            dw_stack_size: usize,
            lp_start_address: extern "system" fn(*mut c_void) -> u32,
            lp_parameter: *mut c_void,
            dw_creation_flags: u32,
            lp_thread_id: *mut u32,
        ) -> usize;
    }

    fn step_main_thread_tick() {
        if !LOGGED_STEP_ENTER.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let tid = unsafe { GetCurrentThreadId() };
            logger::log_sync(format!("[native-bridge] step_main_thread_tick entered on tid={tid}"));
        }
        let now_ms = unsafe { GetTickCount64() };
        let prev_ms = LAST_FRAME_MS.swap(now_ms, std::sync::atomic::Ordering::Relaxed);
        if prev_ms != 0 && now_ms > prev_ms {
            let delta_secs = ((now_ms - prev_ms) as f32) / 1000.0;
            if let Ok(mut guard) = bridge::GLOBAL_BRIDGE.try_lock() {
                if let Some(b) = guard.as_mut() {
                    let prev_tick = b.clock.tick;
                    let cmds = b.tick_from_unity_main_thread(delta_secs);
                    if b.clock.tick > prev_tick {
                        let logged = LOGGED_TICKS.load(std::sync::atomic::Ordering::Relaxed);
                        if logged < 5 {
                            LOGGED_TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            logger::log_async(format!(
                                "[native-bridge] MainThread 20Hz tick={} (dt={:.3}s, drained_cmds={})",
                                b.clock.tick,
                                delta_secs,
                                cmds.len()
                            ));
                        }
                    }
                }
            }
        }
        probe_classes_on_main_thread();
    }

    extern "system" fn hooked_peek_message_w(
        lp_msg: *mut c_void,
        h_wnd: usize,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
        w_remove_msg: u32,
    ) -> i32 {
        let tid = unsafe { GetCurrentThreadId() };
        if !LOGGED_PEEK_TID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            logger::log_sync(format!("[native-bridge] PeekMessageW first tid={tid}"));
        }
        let _ = MAIN_TID.compare_exchange(
            0,
            tid,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        );
        if MAIN_TID.load(std::sync::atomic::Ordering::Relaxed) == tid {
            step_main_thread_tick();
        }
        let orig = ORIG_PEEK_MESSAGE_W.load(std::sync::atomic::Ordering::Relaxed);
        if orig != 0 {
            let f: extern "system" fn(*mut c_void, usize, u32, u32, u32) -> i32 =
                unsafe { core::mem::transmute(orig) };
            f(lp_msg, h_wnd, w_msg_filter_min, w_msg_filter_max, w_remove_msg)
        } else {
            0
        }
    }

    extern "system" fn hooked_dispatch_message_w(lp_msg: *const c_void) -> isize {
        let tid = unsafe { GetCurrentThreadId() };
        if !LOGGED_PEEK_TID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            logger::log_sync(format!("[native-bridge] PeekMessageW first tid={tid}"));
        }
        let _ = MAIN_TID.compare_exchange(
            0,
            tid,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        );
        if MAIN_TID.load(std::sync::atomic::Ordering::Relaxed) == tid {
            step_main_thread_tick();
        }
        let orig = ORIG_DISPATCH_MESSAGE_W.load(std::sync::atomic::Ordering::Relaxed);
        if orig != 0 {
            let f: extern "system" fn(*const c_void) -> isize =
                unsafe { core::mem::transmute(orig) };
            f(lp_msg)
        } else {
            0
        }
    }

    extern "system" fn hooked_qpc(lp_performance_count: *mut i64) -> i32 {
        let tid = unsafe { GetCurrentThreadId() };
        if !LOGGED_QPC_TID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            logger::log_sync(format!("[native-bridge] QPC first tid={tid} MAIN_TID={}", MAIN_TID.load(std::sync::atomic::Ordering::Relaxed)));
        }
        if MAIN_TID.load(std::sync::atomic::Ordering::Relaxed) == tid {
            step_main_thread_tick();
        }
        let orig = ORIG_QPC.load(std::sync::atomic::Ordering::Relaxed);
        if orig != 0 {
            let f: extern "system" fn(*mut i64) -> i32 = unsafe { core::mem::transmute(orig) };
            f(lp_performance_count)
        } else {
            0
        }
    }

    /// Redirect a 7.2.0 `MethodInfo*` (`+0x00` methodPointer) and any matching `Il2CppClass` vtable
    /// slots to `detour_fn`, storing `orig_fn` into `orig_store`. Returns the number of vtable slots updated.
    unsafe fn hook_managed_method_info(
        klass_ptr: usize,
        method_info_addr: usize,
        orig_fn: usize,
        detour_fn: usize,
        orig_store: &std::sync::atomic::AtomicUsize,
    ) -> usize {
        orig_store.store(orig_fn, std::sync::atomic::Ordering::Relaxed);
        *(method_info_addr as *mut usize) = detour_fn;
        let mut vtable_hits = 0usize;
        for off in (0x100usize..0x600).step_by(8) {
            let mut qbuf = [0u8; 8];
            if pe_scanner::win32::safe_read_memory(klass_ptr + off, &mut qbuf) == 8
                && usize::from_le_bytes(qbuf) == orig_fn
            {
                *((klass_ptr + off) as *mut usize) = detour_fn;
                vtable_hits += 1;
            }
        }
        vtable_hits
    }

    fn run_gameplay_detour_slot(
        slot: usize,
        a1: usize,
        a2: usize,
        a3: usize,
        a4: usize,
        a5: usize,
        a6: usize,
    ) -> usize {
        step_main_thread_tick();
        let hit = GAMEPLAY_HITS[slot].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if hit == 0 {
            let label = GAMEPLAY_SLOT_LABELS[slot];
            logger::log_sync(format!(
                "[native-bridge] {label} MethodInfo detour #0 (rcx=0x{a1:x}, rdx=0x{a2:x}, r8=0x{a3:x}, r9=0x{a4:x})"
            ));
        } else if hit < 16 {
            let label = GAMEPLAY_SLOT_LABELS[slot];
            logger::log_async(format!(
                "[native-bridge] {label} MethodInfo detour #{hit} (rcx=0x{a1:x}, rdx=0x{a2:x}, r8=0x{a3:x}, r9=0x{a4:x})"
            ));
            if let Ok(mut guard) = bridge::GLOBAL_BRIDGE.try_lock() {
                if let Some(b) = guard.as_mut() {
                    b.world.record_event(teyvat_core::CoreEventKind::QuestUpdated {
                        quest_id: slot as u32,
                        state: (hit as u8).saturating_add(1),
                    });
                }
            }
        }
        let orig = GAMEPLAY_ORIGS[slot].load(std::sync::atomic::Ordering::Relaxed);
        if orig != 0 {
            let f: extern "C" fn(usize, usize, usize, usize, usize, usize) -> usize =
                unsafe { core::mem::transmute(orig) };
            f(a1, a2, a3, a4, a5, a6)
        } else {
            0
        }
    }

    extern "C" fn gameplay_detour_0(a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize) -> usize {
        run_gameplay_detour_slot(0, a1, a2, a3, a4, a5, a6)
    }
    extern "C" fn gameplay_detour_1(a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize) -> usize {
        run_gameplay_detour_slot(1, a1, a2, a3, a4, a5, a6)
    }
    extern "C" fn gameplay_detour_2(a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize) -> usize {
        run_gameplay_detour_slot(2, a1, a2, a3, a4, a5, a6)
    }
    extern "C" fn gameplay_detour_3(a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize) -> usize {
        run_gameplay_detour_slot(3, a1, a2, a3, a4, a5, a6)
    }

    #[repr(C)]
    struct ProbeRegs {
        rcx: usize,
        rdx: usize,
        r8: usize,
        r9: usize,
        slot: usize,
        r10: usize,
        xmm0: [u8; 16],
        xmm1: [u8; 16],
        xmm2: [u8; 16],
        xmm3: [u8; 16],
    }

    static PROBE_LOG_COUNT: [std::sync::atomic::AtomicU32; MAX_PROBE_SLOTS] = [
        const { std::sync::atomic::AtomicU32::new(0) }; MAX_PROBE_SLOTS
    ];

    extern "C" fn rust_probe_observe(slot: usize, regs: *const ProbeRegs) -> usize {
        if slot >= MAX_PROBE_SLOTS || regs.is_null() {
            return 0;
        }
        step_main_thread_tick();
        let r = unsafe { &*regs };
        let x0 = f32::from_le_bytes([r.xmm0[0], r.xmm0[1], r.xmm0[2], r.xmm0[3]]);
        let x1 = f32::from_le_bytes([r.xmm1[0], r.xmm1[1], r.xmm1[2], r.xmm1[3]]);
        let x2 = f32::from_le_bytes([r.xmm2[0], r.xmm2[1], r.xmm2[2], r.xmm2[3]]);
        let x3 = f32::from_le_bytes([r.xmm3[0], r.xmm3[1], r.xmm3[2], r.xmm3[3]]);
        let has_interesting_float = [x0, x1, x2, x3]
            .iter()
            .any(|v| v.is_finite() && v.abs() > 0.001 && v.abs() < 1_000_000.0);
        let first = !PROBE_FIRED[slot].swap(true, std::sync::atomic::Ordering::Relaxed);
        let count = PROBE_LOG_COUNT[slot].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let label = PROBE_LABELS
            .get()
            .and_then(|v| v.get(slot))
            .map(|s| s.as_str())
            .unwrap_or("unknown");
        if label.starts_with("pkt:") && count < 12 {
            let mut pkt_buf = [0u8; 0x60];
            let read_n = if r.rdx > 0x10000 {
                pe_scanner::win32::safe_read_memory(r.rdx, &mut pkt_buf)
            } else {
                0
            };
            let u32_at = |off: usize| -> u32 {
                if off + 4 <= read_n {
                    u32::from_le_bytes(pkt_buf[off..off + 4].try_into().unwrap())
                } else {
                    0
                }
            };
            let u64_at = |off: usize| -> u64 {
                if off + 8 <= read_n {
                    u64::from_le_bytes(pkt_buf[off..off + 8].try_into().unwrap())
                } else {
                    0
                }
            };
            if label.starts_with("pkt:2257_MergeFrom") {
                let buf_ptr = u64_at(0x10) as usize;
                let pos = u32_at(0x18) as usize;
                let mut raw = [0u8; 24];
                let rn = if buf_ptr > 0x10000 {
                    pe_scanner::win32::safe_read_memory(buf_ptr + 0x20 + pos, &mut raw)
                } else {
                    0
                };
                let hex: Vec<String> = raw[..rn].iter().map(|b| format!("{b:02x}")).collect();
                logger::log_async(format!(
                    "[native-bridge] PKT {label} #{count} this=0x{:x} stream=0x{:x} pos={pos} bytes=[{}]",
                    r.rcx, r.rdx, hex.join(" ")
                ));
            } else if label.starts_with("pkt:2257_handler") {
                logger::log_async(format!(
                    "[native-bridge] PKT {label} #{count} eid(0x40)=0x{:08x} inner(0x28)=0x{:x} f10=0x{:x} u58=0x{:x}",
                    u32_at(0x40), u64_at(0x28), u64_at(0x10), u64_at(0x58)
                ));
            } else if label.starts_with("pkt:23211_handler") {
                let map_ptr = u64_at(0x18) as usize;
                let mut mbuf = [0u8; 0x30];
                let mn = if map_ptr > 0x10000 {
                    pe_scanner::win32::safe_read_memory(map_ptr, &mut mbuf)
                } else {
                    0
                };
                let map_c20 = if mn >= 0x24 {
                    u32::from_le_bytes(mbuf[0x20..0x24].try_into().unwrap())
                } else {
                    0
                };
                let arr_ptr = if mn >= 0x20 {
                    u64::from_le_bytes(mbuf[0x18..0x20].try_into().unwrap()) as usize
                } else {
                    0
                };
                let mut abuf = [0u8; 0x20];
                let an = if arr_ptr > 0x10000 {
                    pe_scanner::win32::safe_read_memory(arr_ptr, &mut abuf)
                } else {
                    0
                };
                let arr_c18 = if an >= 0x1c {
                    u32::from_le_bytes(abuf[0x18..0x1c].try_into().unwrap())
                } else {
                    0
                };
                logger::log_async(format!(
                    "[native-bridge] PKT {label} #{count} eid(0x20)=0x{:08x} map(0x18)=0x{map_ptr:x} c20={map_c20} arr_c18={arr_c18}",
                    u32_at(0x20)
                ));
            } else if label.starts_with("pkt:1530_handler") {
                let list_ptr = u64_at(0x10) as usize;
                let mut lbuf = [0u8; 0x20];
                let ln = if list_ptr > 0x10000 {
                    pe_scanner::win32::safe_read_memory(list_ptr, &mut lbuf)
                } else {
                    0
                };
                let arr_ptr = if ln >= 0x20 {
                    u64::from_le_bytes(lbuf[0x18..0x20].try_into().unwrap()) as usize
                } else {
                    0
                };
                let mut abuf = [0u8; 0x28];
                let an = if arr_ptr > 0x10000 {
                    pe_scanner::win32::safe_read_memory(arr_ptr, &mut abuf)
                } else {
                    0
                };
                let list_cnt = if an >= 0x1c {
                    u32::from_le_bytes(abuf[0x18..0x1c].try_into().unwrap())
                } else {
                    0
                };
                let inner_arr = if an >= 0x18 {
                    u64::from_le_bytes(abuf[0x10..0x18].try_into().unwrap()) as usize
                } else {
                    0
                };
                let mut ibuf = [0u8; 0x28];
                let inn = if inner_arr > 0x10000 && list_cnt > 0 {
                    pe_scanner::win32::safe_read_memory(inner_arr, &mut ibuf)
                } else {
                    0
                };
                let first_eid = if inn >= 0x24 {
                    u32::from_le_bytes(ibuf[0x20..0x24].try_into().unwrap())
                } else {
                    0
                };
                logger::log_async(format!(
                    "[native-bridge] PKT {label} #{count} list=0x{list_ptr:x} cnt={list_cnt} first_eid=0x{first_eid:08x} type(0x28)={}",
                    u32_at(0x28)
                ));
            } else if label.starts_with("pkt:7450_handler") {
                logger::log_async(format!(
                    "[native-bridge] PKT {label} #{count} life_state(0x3c)={} eid(0x4c)=0x{:08x} flag={}",
                    u32_at(0x3c), u32_at(0x4c), r.r8 as u32
                ));
            } else if label.starts_with("pkt:4303_handler") {
                logger::log_async(format!(
                    "[native-bridge] PKT {label} #{count} gadget_eid(0x18)=0x{:08x}",
                    u32_at(0x18)
                ));
            }
        } else if first || (has_interesting_float && count < 6) {
            logger::log_async(format!(
                "[native-bridge] PROBE HIT slot={slot} #{count} {label} (rcx=0x{:x}, rdx=0x{:x}, r8=0x{:x}, r9=0x{:x}, xmm=[{x0:.3}, {x1:.3}, {x2:.3}, {x3:.3}])",
                r.rcx, r.rdx, r.r8, r.r9
            ));
        }
        PROBE_ORIGS[slot].load(std::sync::atomic::Ordering::Relaxed)
    }

    core::arch::global_asm!(
        ".globl probe_common_dispatch",
        "probe_common_dispatch:",
        "sub rsp, 0x98",
        "mov [rsp + 0x20], rcx",
        "mov [rsp + 0x28], rdx",
        "mov [rsp + 0x30], r8",
        "mov [rsp + 0x38], r9",
        "mov [rsp + 0x40], rax",
        "mov [rsp + 0x48], r10",
        "movdqu [rsp + 0x50], xmm0",
        "movdqu [rsp + 0x60], xmm1",
        "movdqu [rsp + 0x70], xmm2",
        "movdqu [rsp + 0x80], xmm3",
        "mov rcx, rax",
        "lea rdx, [rsp + 0x20]",
        "call {observe_fn}",
        "mov r10, rax",
        "movdqu xmm0, [rsp + 0x50]",
        "movdqu xmm1, [rsp + 0x60]",
        "movdqu xmm2, [rsp + 0x70]",
        "movdqu xmm3, [rsp + 0x80]",
        "mov rcx, [rsp + 0x20]",
        "mov rdx, [rsp + 0x28]",
        "mov r8,  [rsp + 0x30]",
        "mov r9,  [rsp + 0x38]",
        "add rsp, 0x98",
        "jmp r10",
        observe_fn = sym rust_probe_observe,
    );

    macro_rules! define_probe_detours {
        ($($idx:expr => $name:ident),* $(,)?) => {
            $(
                #[unsafe(naked)]
                unsafe extern "C" fn $name() {
                    core::arch::naked_asm!(
                        concat!("mov eax, ", stringify!($idx)),
                        "jmp probe_common_dispatch",
                    );
                }
            )*
            const PROBE_DETOUR_FNS: [unsafe extern "C" fn(); 32] = [
                $($name),*
            ];
        };
    }

    define_probe_detours!(
        0 => probe_detour_0, 1 => probe_detour_1, 2 => probe_detour_2, 3 => probe_detour_3,
        4 => probe_detour_4, 5 => probe_detour_5, 6 => probe_detour_6, 7 => probe_detour_7,
        8 => probe_detour_8, 9 => probe_detour_9, 10 => probe_detour_10, 11 => probe_detour_11,
        12 => probe_detour_12, 13 => probe_detour_13, 14 => probe_detour_14, 15 => probe_detour_15,
        16 => probe_detour_16, 17 => probe_detour_17, 18 => probe_detour_18, 19 => probe_detour_19,
        20 => probe_detour_20, 21 => probe_detour_21, 22 => probe_detour_22, 23 => probe_detour_23,
        24 => probe_detour_24, 25 => probe_detour_25, 26 => probe_detour_26, 27 => probe_detour_27,
        28 => probe_detour_28, 29 => probe_detour_29, 30 => probe_detour_30, 31 => probe_detour_31,
    );

    extern "C" fn set_text_detour(this_ptr: usize, str_ptr: usize, method_info: usize) -> usize {
        step_main_thread_tick();
        if str_ptr >= 0x1_0000 {
            let mut lbuf = [0u8; 4];
            if pe_scanner::win32::safe_read_memory(str_ptr + 0x10, &mut lbuf) == 4 {
                let len = i32::from_le_bytes(lbuf).clamp(0, 128) as usize;
                if len >= 8 {
                    let mut u16_bytes = vec![0u8; len * 2];
                    let n = pe_scanner::win32::safe_read_memory(str_ptr + 0x14, &mut u16_bytes);
                    let units: Vec<u16> = u16_bytes[..n - (n % 2)]
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    if let Ok(text) = String::from_utf16(&units) {
                        let hits = SET_TEXT_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if hits < 8 || text.starts_with("OSRELWin") {
                            logger::log_async(format!(
                                "[native-bridge] Text::set_text #{hits} this=0x{this_ptr:x} text='{text}'"
                            ));
                        }
                        if text.starts_with("OSRELWin") {
                            let banner = pe_scanner::format_client_version_banner("7.2.0");
                            let banner_u16: Vec<u16> = banner.encode_utf16().collect();
                            if banner_u16.len() <= len {
                                unsafe {
                                    let len_ptr = (str_ptr + 0x10) as *mut i32;
                                    *len_ptr = banner_u16.len() as i32;
                                    let ch_ptr = (str_ptr + 0x14) as *mut u16;
                                    for (idx, &ch) in banner_u16.iter().enumerate() {
                                        *ch_ptr.add(idx) = ch;
                                    }
                                    if banner_u16.len() < len {
                                        *ch_ptr.add(banner_u16.len()) = 0;
                                    }
                                }
                                logger::log_async(format!(
                                    "[native-bridge] Text::set_text replaced OSRELWin -> '{banner}'"
                                ));
                            }
                        }
                    }
                }
            }
        }
        let tramp = SET_TEXT_TRAMPOLINE.load(std::sync::atomic::Ordering::Relaxed);
        if tramp != 0 {
            let f: extern "C" fn(usize, usize, usize) -> usize =
                unsafe { core::mem::transmute(tramp) };
            f(this_ptr, str_ptr, method_info)
        } else {
            0
        }
    }

    extern "C" fn il2cpp_observer_detour(a1: usize, a2: usize, a3: usize, a4: usize) -> usize {
        let n = OBSERVER_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n < 3 {
            logger::log_async(format!(
                "[native-bridge] il2cpp TrampolineHook observer hit #{n} (rcx=0x{a1:x}, rdx=0x{a2:x})"
            ));
        }
        let tramp = OBSERVER_TRAMPOLINE.load(std::sync::atomic::Ordering::Relaxed);
        if tramp != 0 {
            let f: extern "C" fn(usize, usize, usize, usize) -> usize =
                unsafe { core::mem::transmute(tramp) };
            f(a1, a2, a3, a4)
        } else {
            0
        }
    }

    fn read_safe_ascii_arg(ptr: usize) -> Option<String> {
        if ptr < 0x1_0000 {
            return None;
        }
        let mut buf = [0u8; 64];
        let n = pe_scanner::win32::safe_read_memory(ptr, &mut buf);
        if n < 2 {
            return None;
        }
        let nul = buf[..n].iter().position(|&b| b == 0)?;
        if !(2..=60).contains(&nul) || !buf[..nul].iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            return None;
        }
        core::str::from_utf8(&buf[..nul]).ok().map(|s| s.to_string())
    }

    extern "C" fn cluster_observer_detour(a1: usize, a2: usize, a3: usize, a4: usize) -> usize {
        let s1 = read_safe_ascii_arg(a1);
        let s2 = read_safe_ascii_arg(a2);
        let s3 = read_safe_ascii_arg(a3);
        let s4 = read_safe_ascii_arg(a4);
        let tramp = CLUSTER_TRAMPOLINE.load(std::sync::atomic::Ordering::Relaxed);
        let ret = if tramp != 0 {
            let f: extern "C" fn(usize, usize, usize, usize) -> usize =
                unsafe { core::mem::transmute(tramp) };
            f(a1, a2, a3, a4)
        } else {
            0
        };
        let is_asm_csharp = s2
            .as_deref()
            .is_some_and(|s| s.contains("Assembly-CSharp"));
        if is_asm_csharp && ret >= 0x1_0000 {
            let mut pbuf = [0u8; 8];
            let klass_val = if pe_scanner::win32::safe_read_memory(ret, &mut pbuf) == 8 {
                usize::from_le_bytes(pbuf)
            } else {
                0
            };
            let ns = s3.as_deref().unwrap_or("");
            let cls = s4.as_deref().unwrap_or("");
            let key = format!("{ns}::{cls}");
            let set = ASM_CSHARP_SEEN.get_or_init(|| {
                std::sync::Mutex::new(std::collections::HashSet::new())
            });
            let is_new = set.lock().map(|mut g| g.insert(key.clone())).unwrap_or(false);
            if is_new {
                logger::log_async(format!(
                    "[native-bridge] Assembly-CSharp class: {key} -> Il2CppClass=0x{klass_val:x}"
                ));
            }
        }
        let is_target = [&s1, &s2, &s3, &s4].iter().any(|opt| {
            opt.as_ref().is_some_and(|s| {
                s.contains("FightProp")
                    || s.contains("LifeState")
                    || s.contains("BeingHit")
                    || s.contains("set_text")
                    || s.contains("CoreModule")
                    || s.contains("Text")
            })
        });
        let hit_no = CLUSTER_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if hit_no < 12 || is_target {
            let mut fn_ptr_val = 0usize;
            if ret >= 0x1_0000 {
                let mut pbuf = [0u8; 8];
                if pe_scanner::win32::safe_read_memory(ret, &mut pbuf) == 8 {
                    fn_ptr_val = usize::from_le_bytes(pbuf);
                }
            }
            logger::log_async(format!(
                "[native-bridge] cluster call #{hit_no} a1={s1:?}(0x{a1:x}) a2={s2:?}(0x{a2:x}) a3={s3:?}(0x{a3:x}) a4={s4:?}(0x{a4:x}) -> ret=0x{ret:x} (*ret=0x{fn_ptr_val:x})"
            ));
        }
        ret
    }

    extern "C" fn inner_observer_detour(a1: usize, a2: usize, a3: usize, a4: usize) -> usize {
        let s1 = read_safe_ascii_arg(a1);
        let s2 = read_safe_ascii_arg(a2);
        let s3 = read_safe_ascii_arg(a3);
        let s4 = read_safe_ascii_arg(a4);
        let tramp = INNER_TRAMPOLINE.load(std::sync::atomic::Ordering::Relaxed);
        let ret = if tramp != 0 {
            let f: extern "C" fn(usize, usize, usize, usize) -> usize =
                unsafe { core::mem::transmute(tramp) };
            f(a1, a2, a3, a4)
        } else {
            0
        };
        let is_asm_csharp = s2
            .as_deref()
            .is_some_and(|s| s.contains("Assembly-CSharp"));
        if is_asm_csharp && ret >= 0x1_0000 {
            let mut pbuf = [0u8; 8];
            let klass_val = if pe_scanner::win32::safe_read_memory(ret, &mut pbuf) == 8 {
                usize::from_le_bytes(pbuf)
            } else {
                0
            };
            let ns = s3.as_deref().unwrap_or("");
            let cls = s4.as_deref().unwrap_or("");
            let key = format!("{ns}::{cls}");
            let set = ASM_CSHARP_SEEN.get_or_init(|| {
                std::sync::Mutex::new(std::collections::HashSet::new())
            });
            let is_new = set.lock().map(|mut g| g.insert(key.clone())).unwrap_or(false);
            if is_new {
                logger::log_async(format!(
                    "[native-bridge] Assembly-CSharp class: {key} -> Il2CppClass=0x{klass_val:x}"
                ));
            }
        }
        let is_target = [&s1, &s2, &s3, &s4].iter().any(|opt| {
            opt.as_ref().is_some_and(|s| {
                s.contains("FightProp")
                    || s.contains("LifeState")
                    || s.contains("BeingHit")
                    || s.contains("set_text")
                    || s.contains("Text")
            })
        });
        let hit_no = INNER_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tid = unsafe { GetCurrentThreadId() };
        if hit_no == 0 {
            logger::log_sync(format!("[native-bridge] inner_observer_detour #0 tid={tid}"));
        }
        MAIN_TID.store(tid, std::sync::atomic::Ordering::Relaxed);
        if ret >= 0x1_0000 {
            let mut pbuf = [0u8; 8];
            if pe_scanner::win32::safe_read_memory(ret, &mut pbuf) == 8 {
                let fn_ptr_val = usize::from_le_bytes(pbuf);
                let prefer_capture = s4
                    .as_deref()
                    .is_some_and(|n| n == "Application" || n == "Texture" || n == "Font")
                    || hit_no >= 20;
                if fn_ptr_val >= 0x1_0000 && prefer_capture {
                    let _ = CAPTURED_KLASS.compare_exchange(
                        0,
                        fn_ptr_val,
                        std::sync::atomic::Ordering::Relaxed,
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
                if hit_no < 24 || is_target {
                    logger::log_async(format!(
                        "[native-bridge] inner call #{hit_no} a1={s1:?}(0x{a1:x}) a2={s2:?}(0x{a2:x}) a3={s3:?}(0x{a3:x}) a4={s4:?}(0x{a4:x}) -> ret=0x{ret:x} (*ret=0x{fn_ptr_val:x})"
                    ));
                }
            }
        }
        ret
    }

    fn probe_classes_on_main_thread() {
        let klass0 = CAPTURED_KLASS.load(std::sync::atomic::Ordering::Relaxed);
        let tramp = INNER_TRAMPOLINE.load(std::sync::atomic::Ordering::Relaxed);
        if klass0 == 0
            || tramp == 0
            || !METADATA_READY.load(std::sync::atomic::Ordering::Acquire)
            || LOGGED_TICKS.load(std::sync::atomic::Ordering::Relaxed) < 2
        {
            return;
        }
        if DID_MAIN_THREAD_CLASS_PROBE
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Relaxed,
            )
            .is_err()
        {
            return;
        }
        let il2cpp_base = IL2CPP_BASE_ATOMIC.load(std::sync::atomic::Ordering::Relaxed);
        let il2cpp_size = IL2CPP_SIZE_ATOMIC.load(std::sync::atomic::Ordering::Relaxed);

        let sample_v72 = pe_scanner::extract_v72_class_methods(
            klass0,
            il2cpp_base,
            il2cpp_size,
            pe_scanner::win32::safe_read_memory,
        );
        logger::log_sync(format!(
            "[native-bridge] Il2CppClass 7.2.0 layout on 0x{klass0:x} (+0x30 methods_arr): {} methods",
            sample_v72.len()
        ));
        for m in sample_v72.iter().take(4) {
            logger::log_sync(format!(
                "[native-bridge]   sample MethodInfo=0x{:x} fn=0x{:x} inv=0x{:x} idx=0x{:x} q28=0x{:x}",
                m.method_info_addr, m.method_pointer, m.invoker_pointer, m.method_index, m.q28
            ));
        }

        let find_class: extern "C" fn(*mut usize, *const u8, *const u8, *const u8) -> *mut usize =
            unsafe { core::mem::transmute(tramp) };
        let queries = [
            ("UnityEngine.CoreModule.dll\0", "UnityEngine\0", "GameObject\0"),
            ("UnityEngine.UI.dll\0", "UnityEngine.UI\0", "Text\0"),
            ("Assembly-CSharp.dll\0", "MoleMole\0", "BaseEntity\0"),
            ("Assembly-CSharp.dll\0", "MoleMole\0", "MonsterEntity\0"),
            ("Assembly-CSharp.dll\0", "MoleMole\0", "AvatarEntity\0"),
        ];
        let mut _hooked_method = false;
        for (asm, ns, cls) in queries {
            let mut out_buf = [0usize; 8];
            let _ = find_class(out_buf.as_mut_ptr(), asm.as_ptr(), ns.as_ptr(), cls.as_ptr());
            let klass_ptr = out_buf[0];
            let cls_name = cls.trim_end_matches('\0');
            if klass_ptr < 0x1_0000 {
                logger::log_sync(format!(
                    "[native-bridge] MainThread resolve {cls_name} -> NULL (0x{klass_ptr:x})"
                ));
                continue;
            }
            let methods = pe_scanner::extract_v72_class_methods(
                klass_ptr,
                il2cpp_base,
                il2cpp_size,
                pe_scanner::win32::safe_read_memory,
            );
            logger::log_sync(format!(
                "[native-bridge] MainThread resolved {cls_name} @ Il2CppClass=0x{klass_ptr:x} methods={}",
                methods.len()
            ));
            for (m_i, m) in methods.iter().enumerate() {
                let (mi, fn_ptr, inv_ptr, idx, q28) = (
                    m.method_info_addr,
                    m.method_pointer,
                    m.invoker_pointer,
                    m.method_index,
                    m.q28,
                );
                if m_i < 12 {
                    logger::log_sync(format!(
                        "[native-bridge]   {cls_name}[{m_i}] MethodInfo=0x{mi:x} fn=0x{fn_ptr:x} inv=0x{inv_ptr:x} idx=0x{idx:x} q28=0x{q28:x}"
                    ));
                }
                let is_set_text = cls_name == "Text" && idx == 0x72be;
                if is_set_text && (il2cpp_base..il2cpp_base + il2cpp_size).contains(&fn_ptr) {
                    let mut code = [0u8; 32];
                    let cn = pe_scanner::win32::safe_read_memory(fn_ptr, &mut code);
                    let steal_opt = hook::compute_safe_steal_len(&code[..cn]);
                    if let Some(steal_len) = steal_opt {
                        if let Some(th) = unsafe {
                            hook::TrampolineHook::install(
                                fn_ptr,
                                set_text_detour as *const () as usize,
                                steal_len,
                            )
                        } {
                            SET_TEXT_TRAMPOLINE.store(
                                th.trampoline,
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            logger::log_sync(format!(
                                "[native-bridge] TrampolineHook installed on Text::set_text (idx=0x{idx:x}) @ 0x{fn_ptr:x} (steal={steal_len}, tramp=0x{:x})",
                                th.trampoline
                            ));
                            core::mem::forget(th);
                            _hooked_method = true;
                        }
                    } else {
                        let vtable_hits = unsafe {
                            hook_managed_method_info(
                                klass_ptr,
                                mi,
                                fn_ptr,
                                set_text_detour as *const () as usize,
                                &SET_TEXT_TRAMPOLINE,
                            )
                        };
                        logger::log_sync(format!(
                            "[native-bridge] Text::set_text MethodInfo+vtable hook installed (MethodInfo=0x{mi:x}, fn=0x{fn_ptr:x}, vtable_slots={vtable_hits})"
                        ));
                        _hooked_method = true;
                    }
                }
            }
        }
        return;
    }

    extern "system" fn bridge_worker(_param: *mut c_void) -> u32 {
        unsafe {
            let _ = teyvat_bridge_init(core::ptr::null(), core::ptr::null());
            let (_mod_base, _) = pe_scanner::win32::discover_main_sections();
            if false {
            if let Some(orig) = hook::install_iat_hook(
                _mod_base,
                "USER32.dll",
                "PeekMessageW",
                hooked_peek_message_w as *const () as usize,
            ) {
                ORIG_PEEK_MESSAGE_W.store(orig, std::sync::atomic::Ordering::Relaxed);
                logger::log_async(format!(
                    "[native-bridge] MainThread IAT hook installed on USER32!PeekMessageW (orig=0x{orig:x})"
                ));
            }
            if let Some(orig) = hook::install_iat_hook(
                _mod_base,
                "USER32.dll",
                "DispatchMessageW",
                hooked_dispatch_message_w as *const () as usize,
            ) {
                ORIG_DISPATCH_MESSAGE_W.store(orig, std::sync::atomic::Ordering::Relaxed);
                logger::log_async(format!(
                    "[native-bridge] MainThread IAT hook installed on USER32!DispatchMessageW (orig=0x{orig:x})"
                ));
            }
            if let Some(orig) = hook::install_iat_hook(
                _mod_base,
                "KERNEL32.dll",
                "QueryPerformanceCounter",
                hooked_qpc as *const () as usize,
            ) {
                ORIG_QPC.store(orig, std::sync::atomic::Ordering::Relaxed);
                logger::log_async(format!(
                    "[native-bridge] MainThread IAT hook installed on KERNEL32!QueryPerformanceCounter (orig=0x{orig:x})"
                ));
            }
            }

            let cluster_addrs = [0x1414_de090usize, 0x1414_de1d0, 0x1414_de290, 0x1405_17220];
            let inspections = pe_scanner::inspect_function_cluster(
                &cluster_addrs,
                pe_scanner::win32::safe_read_memory,
            );
            let mut hooked_cluster = false;
            for ins in &inspections {
                let hex: String = ins
                    .bytes
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                logger::log_async(format!(
                    "[native-bridge] cluster fn @ 0x{:x} steal={:?} calls={:?} jmps={:?} bytes[0..{}]: {hex}",
                    ins.addr,
                    ins.steal_len,
                    ins.call_targets.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>(),
                    ins.jmp_targets.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>(),
                    ins.bytes.len()
                ));
                if false && !hooked_cluster && ins.addr != 0x1405_17220 {
                    if let Some(steal_len) = ins.steal_len {
                        if let Some(th) = hook::TrampolineHook::install(
                            ins.addr,
                            cluster_observer_detour as *const () as usize,
                            steal_len,
                        ) {
                            CLUSTER_TRAMPOLINE.store(
                                th.trampoline,
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            logger::log_async(format!(
                                "[native-bridge] Cluster TrampolineHook installed @ 0x{:x} (steal={steal_len}, tramp=0x{:x})",
                                ins.addr, th.trampoline
                            ));
                            core::mem::forget(th);
                            hooked_cluster = true;
                        }
                    }
                }
            }

            let (_, main_secs) = pe_scanner::win32::discover_main_sections();
            let (il2cpp_base, il2cpp_size) = main_secs
                .iter()
                .find(|s| s.name == "il2cpp")
                .map(|s| (s.base, s.size))
                .unwrap_or((0x146d2_b000, 0x136d_4af0));
            IL2CPP_BASE_ATOMIC.store(il2cpp_base, std::sync::atomic::Ordering::Relaxed);
            IL2CPP_SIZE_ATOMIC.store(il2cpp_size, std::sync::atomic::Ordering::Relaxed);

            let mut buf_d48 = [0u8; 64];
            let n_d48 = pe_scanner::win32::safe_read_memory(0x141f_e0d48, &mut buf_d48);
            let steal_d48 = hook::compute_safe_steal_len(&buf_d48[..n_d48]);
            let hex_d48: String = buf_d48[..n_d48]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
            logger::log_async(format!(
                "[native-bridge] inner fn @ 0x141fe0d48 steal={steal_d48:?} bytes[0..{n_d48}]: {hex_d48}"
            ));

            for (label, rstart, rlen) in [
                ("0x1414de090..0x1414de400", 0x1414_de090usize, 0x370usize),
                ("0x141fe0d48..0x141fe1000", 0x141f_e0d48usize, 0x2b8usize),
            ] {
                let xfers = pe_scanner::scan_range_il2cpp_transfers(
                    rstart,
                    rlen,
                    il2cpp_base,
                    il2cpp_size,
                    pe_scanner::win32::safe_read_memory,
                );
                let il2cpp_xfers: Vec<String> = xfers
                    .iter()
                    .filter(|x| x.into_il2cpp)
                    .map(|x| format!("0x{:x}:{}->0x{:x}", x.insn_addr, x.kind, x.target_addr))
                    .collect();
                let preview: Vec<String> = xfers
                    .iter()
                    .take(12)
                    .map(|x| format!("0x{:x}:{}->0x{:x}", x.insn_addr, x.kind, x.target_addr))
                    .collect();
                logger::log_async(format!(
                    "[native-bridge] range {label} transfers={} into_il2cpp={:?} preview={:?}",
                    xfers.len(),
                    il2cpp_xfers,
                    preview
                ));
            }

            let inner_target = if let Some(st) = steal_d48 {
                Some((0x141f_e0d48usize, st))
            } else {
                inspections
                    .iter()
                    .find(|i| i.addr == 0x1414_de290)
                    .and_then(|i| i.steal_len.map(|st| (i.addr, st)))
            };
            if false {
            if let Some((t_addr, t_steal)) = inner_target {
                if let Some(th) = hook::TrampolineHook::install(
                    t_addr,
                    inner_observer_detour as *const () as usize,
                    t_steal,
                ) {
                    INNER_TRAMPOLINE.store(th.trampoline, std::sync::atomic::Ordering::Relaxed);
                    logger::log_async(format!(
                        "[native-bridge] Inner TrampolineHook installed @ 0x{t_addr:x} (steal={t_steal}, tramp=0x{:x})",
                        th.trampoline
                    ));
                    core::mem::forget(th);
                }
            }
            }
        }
        // Poll safely for decrypted IL2CPP metadata in RAM (up to 60s without blocking Unity)
        for attempt in 0..240 {
            if let Some((meta_base, meta_size, kind)) =
                pe_scanner::win32::find_decrypted_metadata_in_ram()
            {
                logger::log_async(format!(
                    "[native-bridge] decrypted metadata found ({kind:?}) at 0x{meta_base:x} size=0x{meta_size:x} (attempt {attempt})"
                ));
                METADATA_READY.store(true, std::sync::atomic::Ordering::Release);
                let mut meta_buf = vec![0u8; meta_size.min(0x1000)];
                let meta_read = pe_scanner::win32::safe_read_memory(meta_base, &mut meta_buf);
                let meta_slice = &meta_buf[..meta_read];
                let hex_hdr: String = meta_slice[..meta_slice.len().min(64)]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                logger::log_async(format!("[native-bridge] metadata[0..64]: {hex_hdr}"));
                let parsed = pe_scanner::Il2CppMetadataHeader::from_bytes(meta_slice);
                if let Some(hdr) = parsed {
                    logger::log_async(format!(
                        "[native-bridge] IL2CPP v{} strings={} methods={} types={}",
                        hdr.version, hdr.string_count, hdr.methods_count, hdr.type_definitions_count
                    ));
                } else {
                    logger::log_async("[native-bridge] metadata magic 0xFAB11BAF not at offset 0 (custom/masked header)".to_string());
                }
                let full_meta = pe_scanner::win32::safe_read_region_chunked(
                    meta_base,
                    meta_size.min(96 * 1024 * 1024),
                );
                for (label, va) in pe_scanner::scan_metadata_target_strings(&full_meta, meta_base) {
                    logger::log_async(format!(
                        "[native-bridge] metadata symbol '{label}' string @ 0x{va:x}"
                    ));
                }
                let (_, sections) = pe_scanner::win32::discover_main_sections();
                if let Some(il2cpp) = sections.iter().find(|s| s.name == "il2cpp") {
                    if false {
                    let target_secs = [".text", ".rdata", ".data", "il2cpp"];
                    let mut loaded_secs: Vec<(&str, usize, Vec<u8>)> = Vec::new();
                    let mut xref_targets: Vec<usize> = vec![
                        0x142b_a8000,
                        0x14cf_3ca6c,
                        0x1525_ff604,
                        0x1525_ff620,
                        0x143b_100d8,
                    ];
                    for sec_name in target_secs {
                        if let Some(sec) = sections.iter().find(|s| s.name == sec_name) {
                            let buf =
                                pe_scanner::win32::safe_read_region_chunked(sec.base, sec.size);
                            logger::log_async(format!(
                                "[native-bridge] read section {sec_name} (0x{:x}..0x{:x}, {} bytes)",
                                sec.base,
                                sec.base + buf.len(),
                                buf.len()
                            ));
                            if sec_name == ".rdata" {
                                for va in pe_scanner::find_string_vas(
                                    &buf,
                                    sec.base,
                                    b"mscorlib.dll\0",
                                ) {
                                    xref_targets.push(va as usize);
                                }
                            }
                            loaded_secs.push((sec_name, sec.base, buf));
                        }
                    }

                    for (sec_name, sec_base, sec_buf) in &loaded_secs {
                        if *sec_name == ".rdata" {
                            let banner = pe_scanner::format_client_version_banner("7.2.0");
                            let patched = pe_scanner::win32::patch_osrelwin_banner_in_memory(
                                sec_buf,
                                *sec_base,
                                &banner,
                            );
                            logger::log_async(format!(
                                "[native-bridge] OSRELWin banner patch ('{banner}') in .rdata: {} hit(s) {:?}",
                                patched.len(),
                                patched.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>()
                            ));
                        }
                        logger::log_sync(format!("[native-bridge] scanning {sec_name} CodeRegistration v24..."));
                        let v24_regs = pe_scanner::scan_code_registration_v24(
                            sec_buf,
                            *sec_base,
                            il2cpp.base,
                            il2cpp.size,
                            pe_scanner::win32::safe_read_memory,
                        );
                        logger::log_sync(format!(
                            "[native-bridge] {sec_name} CodeRegistration v24 (u32) hits: {}",
                            v24_regs.len()
                        ));
                        for (idx_c, c) in v24_regs.iter().enumerate() {
                            let sample = pe_scanner::win32::safe_read_ptr_quad(c.method_pointers_addr)
                                .unwrap_or([0; 4]);
                            logger::log_async(format!(
                                "[native-bridge] CodeReg v24 ({sec_name}) struct=0x{:x} count={} ptrs=0x{:x} sample=[0x{:x}, 0x{:x}, 0x{:x}, 0x{:x}]",
                                c.struct_addr,
                                c.method_pointers_count,
                                c.method_pointers_addr,
                                sample[0],
                                sample[1],
                                sample[2],
                                sample[3]
                            ));
                            if idx_c == 0 {
                                // 1. Inspect first 32 bytes of methodPointers[0..8]
                                let mut ptrs8 = [0u8; 64];
                                if pe_scanner::win32::safe_read_memory(
                                    c.method_pointers_addr,
                                    &mut ptrs8,
                                ) == 64
                                {
                                    for i in 0..8usize {
                                        let fn_va = u64::from_le_bytes(
                                            ptrs8[i * 8..i * 8 + 8].try_into().unwrap(),
                                        ) as usize;
                                        let mut code = [0u8; 32];
                                        let cn =
                                            pe_scanner::win32::safe_read_memory(fn_va, &mut code);
                                        let hex: String = code[..cn]
                                            .iter()
                                            .map(|b| format!("{b:02x}"))
                                            .collect::<Vec<_>>()
                                            .join(" ");
                                        let steal = hook::compute_safe_steal_len(&code[..cn]);
                                        logger::log_async(format!(
                                            "[native-bridge] methodPointers[{i}] @ 0x{fn_va:x} steal={steal:?} bytes[0..{cn}]: {hex}"
                                        ));
                                    }
                                }
                                // 2. Cross-reference FightProp/LifeState/BeingHit/set_text in metadata -> methodPointers
                                let (str_base_opt, mut defs) =
                                    pe_scanner::scan_v24_method_definitions(
                                        &full_meta,
                                        &["FightProp", "LifeState", "BeingHit", "set_text"],
                                        c.method_pointers_count,
                                    );
                                if defs.is_empty() {
                                    if let Some(sb) = str_base_opt {
                                        defs = pe_scanner::scan_v24_methods_by_name_index(
                                            &full_meta,
                                            sb,
                                            &["FightProp", "LifeState", "BeingHit", "set_text"],
                                            c.method_pointers_count,
                                        );
                                    }
                                }
                                logger::log_async(format!(
                                    "[native-bridge] metadata str_base={str_base_opt:?} resolved_defs={}",
                                    defs.len()
                                ));
                                let mut hooked_target = false;
                                for d in &defs {
                                    let mut fn_buf = [0u8; 8];
                                    let slot_addr = c.method_pointers_addr
                                        + (d.method_index as usize) * 8;
                                    let fn_va = if pe_scanner::win32::safe_read_memory(
                                        slot_addr,
                                        &mut fn_buf,
                                    ) == 8
                                    {
                                        usize::from_le_bytes(fn_buf)
                                    } else {
                                        0
                                    };
                                    logger::log_async(format!(
                                        "[native-bridge]   method '{}' idx={} token=0x{:08x} -> 0x{:x}",
                                        d.name, d.method_index, d.token, fn_va
                                    ));
                                    if !hooked_target
                                        && fn_va >= il2cpp.base
                                        && fn_va < il2cpp.base + il2cpp.size
                                    {
                                        let mut code = [0u8; 32];
                                        let cn =
                                            pe_scanner::win32::safe_read_memory(fn_va, &mut code);
                                        if let Some(steal_len) =
                                            hook::compute_safe_steal_len(&code[..cn])
                                        {
                                            if let Some(th) = unsafe {
                                                hook::TrampolineHook::install(
                                                    fn_va,
                                                    il2cpp_observer_detour as *const () as usize,
                                                    steal_len,
                                                )
                                            } {
                                                OBSERVER_TRAMPOLINE.store(
                                                    th.trampoline,
                                                    std::sync::atomic::Ordering::Relaxed,
                                                );
                                                logger::log_async(format!(
                                                    "[native-bridge] TrampolineHook observer installed on '{}' @ 0x{fn_va:x} (steal={steal_len}, tramp=0x{:x})",
                                                    d.name, th.trampoline
                                                ));
                                                core::mem::forget(th);
                                                hooked_target = true;
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if *sec_name == "il2cpp" {
                            let prologues_15 = pe_scanner::scan_aob_all(
                                sec_buf,
                                *sec_base,
                                "48 89 5C 24 ?? 48 89 74 24 ?? 57 48 83 EC ??",
                                16,
                            );
                            let prologues_short = pe_scanner::scan_aob_all(
                                sec_buf,
                                *sec_base,
                                "40 53 48 83 EC ??",
                                8,
                            );
                            logger::log_async(format!(
                                "[native-bridge] il2cpp AOB 15-byte prologues ({} hits): {:?}",
                                prologues_15.len(),
                                prologues_15.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>()
                            ));
                            logger::log_async(format!(
                                "[native-bridge] il2cpp AOB short prologues ({} hits): {:?}",
                                prologues_short.len(),
                                prologues_short.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>()
                            ));
                            if let Some(&first_safe_target) = prologues_15.first() {
                                if let Some(th) = unsafe {
                                    hook::TrampolineHook::install(
                                        first_safe_target,
                                        il2cpp_observer_detour as *const () as usize,
                                        15,
                                    )
                                } {
                                    OBSERVER_TRAMPOLINE.store(
                                        th.trampoline,
                                        std::sync::atomic::Ordering::Relaxed,
                                    );
                                    logger::log_async(format!(
                                        "[native-bridge] TrampolineHook observer installed @ 0x{first_safe_target:x} (trampoline=0x{:x})",
                                        th.trampoline
                                    ));
                                    core::mem::forget(th);
                                }
                            }
                        }

                        if *sec_name == ".text" || *sec_name == "il2cpp" {
                            let xrefs = pe_scanner::scan_rip_lea_xrefs(
                                sec_buf,
                                *sec_base,
                                &xref_targets,
                                32,
                            );
                            logger::log_async(format!(
                                "[native-bridge] {sec_name} RIP-rel LEA XREFs: {}",
                                xrefs.len()
                            ));
                            for xr in &xrefs {
                                let rel = xr.insn_addr - *sec_base;
                                let win_end = (rel + 32).min(sec_buf.len());
                                let mut call_va = None;
                                for k in rel + 7..win_end.saturating_sub(5) {
                                    if sec_buf[k] == 0xE8 {
                                        let disp = i32::from_le_bytes(
                                            sec_buf[k + 1..k + 5].try_into().unwrap(),
                                        );
                                        let target_call = (*sec_base + k + 5)
                                            .wrapping_add_signed(disp as isize);
                                        call_va = Some(target_call);
                                        break;
                                    }
                                }
                                logger::log_async(format!(
                                    "[native-bridge]   XREF ({sec_name}) insn=0x{:x} reg=r{} -> target=0x{:x} next_call={:?}",
                                    xr.insn_addr,
                                    xr.reg,
                                    xr.target_addr,
                                    call_va.map(|a| format!("0x{a:x}"))
                                ));
                            }
                        }
                    }
                    }

                    // 1. Resolve via IL2CPP C API if exported, otherwise scan live MethodInfo structs
                    let mut hooked_live = false;
                    if let Some(api) = pe_scanner::win32::Il2CppRuntimeApi::try_resolve() {
                        logger::log_async("[native-bridge] Il2CppRuntimeApi resolved via GetProcAddress".to_string());
                        for (ns, cls, mth, argc) in [
                            ("UnityEngine.UI", "Text", "set_text", 1),
                            ("MoleMole", "BaseEntity", "GetFightProp", 1),
                            ("MoleMole", "BaseEntity", "SetLifeState", 1),
                        ] {
                            if let Some((minfo, fn_ptr)) = api.resolve_method(ns, cls, mth, argc) {
                                logger::log_async(format!(
                                    "[native-bridge] il2cpp_api {ns}.{cls}::{mth} MethodInfo=0x{minfo:x} fn=0x{fn_ptr:x}"
                                ));
                                if !hooked_live && fn_ptr >= il2cpp.base && fn_ptr < il2cpp.base + il2cpp.size {
                                    let mut code = [0u8; 32];
                                    let cn = pe_scanner::win32::safe_read_memory(fn_ptr, &mut code);
                                    if let Some(steal_len) = hook::compute_safe_steal_len(&code[..cn]) {
                                        if let Some(th) = unsafe {
                                            hook::TrampolineHook::install(
                                                fn_ptr,
                                                il2cpp_observer_detour as *const () as usize,
                                                steal_len,
                                            )
                                        } {
                                            OBSERVER_TRAMPOLINE.store(th.trampoline, std::sync::atomic::Ordering::Relaxed);
                                            logger::log_async(format!(
                                                "[native-bridge] TrampolineHook observer installed on {cls}::{mth} @ 0x{fn_ptr:x} (steal={steal_len})"
                                            ));
                                            core::mem::forget(th);
                                            hooked_live = true;
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        logger::log_async("[native-bridge] il2cpp_* exports stripped in merged exe; scanning live MethodInfo structs in MEM_PRIVATE...".to_string());
                        let live_minfos = pe_scanner::win32::scan_private_heap_method_infos(
                            il2cpp.base,
                            il2cpp.size,
                            &["set_text", "FightProp", "LifeState", "BeingHit"],
                        );
                        if !std::path::Path::new("metadata_decrypted_7.2.0.bin").exists() {
                            if std::fs::write("metadata_decrypted_7.2.0.bin", &full_meta).is_ok() {
                                logger::log_sync(format!(
                                    "[native-bridge] dumped metadata_decrypted_7.2.0.bin ({} bytes, base=0x{:x})",
                                    full_meta.len(),
                                    meta_base
                                ));
                            }
                        }
                        logger::log_async(format!(
                            "[native-bridge] live MethodInfo hits in MEM_PRIVATE: {}",
                            live_minfos.len()
                        ));
                        let cached_hits = std::fs::read_to_string("il2cpp_7.2.0_manifest.json")
                            .ok()
                            .map(|s| pe_scanner::parse_v72_manifest_json(&s))
                            .filter(|v| {
                                v.first().is_some_and(|first| {
                                    let mut hdr = [0u8; 0x38];
                                    pe_scanner::win32::safe_read_memory(first.klass_addr, &mut hdr)
                                        == 0x38
                                        && u64::from_le_bytes(hdr[0x30..0x38].try_into().unwrap())
                                            != 0
                                })
                            });
                        let class_hits = if let Some(hits) = cached_hits {
                            logger::log_sync(format!(
                                "[native-bridge] loaded il2cpp_7.2.0_manifest.json directly ({} classes)",
                                hits.len()
                            ));
                            hits
                        } else {
                            let hits = pe_scanner::scan_v72_il2cpp_classes_in_meta(
                                &full_meta,
                                meta_base,
                                il2cpp.base,
                                il2cpp.size,
                                &[
                                    "Text", "Avatar", "Monster", "Entity", "Gadget", "Scene", "Player",
                                    "FightProp", "LifeState", "BeingHit", "Damage", "Hurt", "Hp", "Combat",
                                ],
                                512,
                                pe_scanner::win32::safe_read_memory,
                            );
                            logger::log_async(format!(
                                "[native-bridge] 7.2.0 gameplay Il2CppClass hits: {}",
                                hits.len()
                            ));
                            let manifest_json = pe_scanner::format_v72_manifest_json(&hits);
                            if std::fs::write("il2cpp_7.2.0_manifest.json", &manifest_json).is_ok() {
                                logger::log_sync(format!(
                                    "[native-bridge] exported il2cpp_7.2.0_manifest.json ({} classes, {} bytes)",
                                    hits.len(),
                                    manifest_json.len()
                                ));
                            }
                            hits
                        };
                        // Re-attach Text::set_text hook via manifest/known 7.2.0 MethodInfo (0x50001116e20 / 0x500011175b0)
                        let mut hooked_text = false;
                        if let Some(text_cls) = class_hits
                            .iter()
                            .find(|h| h.name == "Text" && h.methods.len() >= 60)
                        {
                            if let Some(m) = text_cls.methods.iter().find(|m| m.method_index == 0x72be) {
                                let vtable_hits = unsafe {
                                    hook_managed_method_info(
                                        text_cls.klass_addr,
                                        m.method_info_addr,
                                        m.method_pointer,
                                        set_text_detour as *const () as usize,
                                        &SET_TEXT_TRAMPOLINE,
                                    )
                                };
                                logger::log_sync(format!(
                                    "[native-bridge] Text::set_text MethodInfo+vtable hook installed (MethodInfo=0x{:x}, fn=0x{:x}, vtable_slots={vtable_hits})",
                                    m.method_info_addr, m.method_pointer
                                ));
                                hooked_text = true;
                            }
                        }
                        if !hooked_text {
                            let text_klass = 0x5000_1116_e20usize;
                            let text_mi = 0x5000_1117_5b0usize;
                            let mut mbuf = [0u8; 0x24];
                            if pe_scanner::win32::safe_read_memory(text_mi, &mut mbuf) == 0x24 {
                                let fn_ptr =
                                    u64::from_le_bytes(mbuf[0..8].try_into().unwrap()) as usize;
                                let idx = u32::from_le_bytes(mbuf[0x20..0x24].try_into().unwrap());
                                if idx == 0x72be
                                    && (il2cpp.base..il2cpp.base + il2cpp.size).contains(&fn_ptr)
                                {
                                    let vtable_hits = unsafe {
                                        hook_managed_method_info(
                                            text_klass,
                                            text_mi,
                                            fn_ptr,
                                            set_text_detour as *const () as usize,
                                            &SET_TEXT_TRAMPOLINE,
                                        )
                                    };
                                    logger::log_sync(format!(
                                        "[native-bridge] Text::set_text MethodInfo+vtable hook installed (MethodInfo=0x{text_mi:x}, fn=0x{fn_ptr:x}, vtable_slots={vtable_hits})"
                                    ));
                                }
                            }
                        }

                        // Wire classified targets: VCAvatarModel [17, 24, 5, 12] + AOT relocated probes on
                        // MonoCombatBars, MonoCombatBillboard, CombatSyncTask
                        let avatar_model_indices: [usize; 4] = [17, 24, 5, 12];
                        let mut probe_labels = Vec::with_capacity(MAX_PROBE_SLOTS);
                        let mut slot_idx = 0usize;
                        if let Some(hit) = class_hits.iter().find(|h| h.name == "VCAvatarModel") {
                            for &mi_idx in &avatar_model_indices {
                                if slot_idx >= MAX_PROBE_SLOTS {
                                    break;
                                }
                                if let Some(m) = hit.methods.get(mi_idx) {
                                    if m.invoker_pointer != 0
                                        && (il2cpp.base..il2cpp.base + il2cpp.size)
                                            .contains(&m.method_pointer)
                                    {
                                        let vtable_hits = unsafe {
                                            hook_managed_method_info(
                                                hit.klass_addr,
                                                m.method_info_addr,
                                                m.method_pointer,
                                                PROBE_DETOUR_FNS[slot_idx] as *const () as usize,
                                                &PROBE_ORIGS[slot_idx],
                                            )
                                        };
                                        probe_labels.push(format!(
                                            "VCAvatarModel[{mi_idx}] idx=0x{:x} fn=0x{:x} params={} vt={vtable_hits}",
                                            m.method_index, m.method_pointer, m.params_count
                                        ));
                                        slot_idx += 1;
                                    }
                                }
                            }
                        }
                        let aot_targets: [(&str, &[usize]); 3] = [
                            ("MonoCombatBars", &[45, 33, 15, 63, 5, 20, 46, 31]),
                            ("MonoCombatBillboard", &[17, 10, 40, 38, 39, 16]),
                            ("CombatSyncTask", &[2]),
                        ];
                        for (cname, indices) in aot_targets {
                            if let Some(hit) = class_hits.iter().find(|h| h.name == cname) {
                                for &mi_idx in indices {
                                    if slot_idx >= MAX_PROBE_SLOTS {
                                        break;
                                    }
                                    let Some(m) = hit.methods.get(mi_idx) else {
                                        continue;
                                    };
                                    if !(il2cpp.base..il2cpp.base + il2cpp.size)
                                        .contains(&m.method_pointer)
                                    {
                                        continue;
                                    }
                                    if let Some(th) = unsafe {
                                        hook::TrampolineHook::install_relocated(
                                            m.method_pointer,
                                            PROBE_DETOUR_FNS[slot_idx] as *const () as usize,
                                        )
                                    } {
                                        PROBE_ORIGS[slot_idx].store(
                                            th.trampoline,
                                            std::sync::atomic::Ordering::Relaxed,
                                        );
                                        let steal_len = th.slot.installed;
                                        core::mem::forget(th);
                                        probe_labels.push(format!(
                                            "{cname}[{mi_idx}] AOT-reloc idx=0x{:x} fn=0x{:x} params={} ok={steal_len}",
                                            m.method_index, m.method_pointer, m.params_count
                                        ));
                                        slot_idx += 1;
                                    } else {
                                        logger::log_async(format!(
                                            "[native-bridge] skipped {cname}[{mi_idx}] fn=0x{:x} (reloc decode failed)",
                                            m.method_pointer
                                        ));
                                    }
                                }
                            }
                        }
                        let pkt_targets: [(&str, usize); 6] = [
                            ("pkt:2257_MergeFrom", 0x15420_4e60usize),
                            ("pkt:2257_handler", 0x14aa4_e670usize),
                            ("pkt:23211_handler", 0x14aa4_d8c0usize),
                            ("pkt:7450_handler", 0x14aa4_df00usize),
                            ("pkt:4303_handler", 0x14b32_f180usize),
                            ("pkt:1530_handler", 0x14aa4_de60usize),
                        ];
                        for (pname, va) in pkt_targets {
                            if slot_idx >= MAX_PROBE_SLOTS {
                                break;
                            }
                            if let Some(th) = unsafe {
                                hook::TrampolineHook::install_relocated(
                                    va,
                                    PROBE_DETOUR_FNS[slot_idx] as *const () as usize,
                                )
                            } {
                                PROBE_ORIGS[slot_idx].store(
                                    th.trampoline,
                                    std::sync::atomic::Ordering::Relaxed,
                                );
                                let steal_len = th.slot.installed;
                                core::mem::forget(th);
                                probe_labels.push(format!("{pname} @ 0x{va:x} steal={steal_len}"));
                                slot_idx += 1;
                            } else {
                                logger::log_async(format!(
                                    "[native-bridge] skipped {pname} @ 0x{va:x} (reloc decode failed)"
                                ));
                            }
                        }
                        for (i, lbl) in probe_labels.iter().enumerate() {
                            logger::log_async(format!("[native-bridge] probe[{i}] = {lbl}"));
                        }
                        let _ = PROBE_LABELS.set(probe_labels);
                        logger::log_sync(format!(
                            "[native-bridge] installed {slot_idx} probes (VCAvatarModel + MonoCombatBars/Billboard/CombatSyncTask AOT-reloc)"
                        ));
                        for hit in class_hits.iter().take(16) {
                            logger::log_async(format!(
                                "[native-bridge] 7.2.0 Il2CppClass '{}' @ 0x{:x} methods={}",
                                hit.name,
                                hit.klass_addr,
                                hit.methods.len()
                            ));
                        }
                        for lm in &live_minfos {
                            logger::log_async(format!(
                                "[native-bridge]   MethodInfo=0x{:x} fn=0x{:x} inv=0x{:x} name='{}'",
                                lm.method_info_addr, lm.method_pointer, lm.invoker_pointer, lm.name
                            ));
                            if !hooked_live {
                                let mut code = [0u8; 32];
                                let cn = pe_scanner::win32::safe_read_memory(lm.method_pointer, &mut code);
                                if let Some(steal_len) = hook::compute_safe_steal_len(&code[..cn]) {
                                    if let Some(th) = unsafe {
                                        hook::TrampolineHook::install(
                                            lm.method_pointer,
                                            il2cpp_observer_detour as *const () as usize,
                                            steal_len,
                                        )
                                    } {
                                        OBSERVER_TRAMPOLINE.store(th.trampoline, std::sync::atomic::Ordering::Relaxed);
                                        logger::log_async(format!(
                                            "[native-bridge] TrampolineHook observer installed on '{}' @ 0x{:x} (steal={steal_len})",
                                            lm.name, lm.method_pointer
                                        ));
                                        core::mem::forget(th);
                                        hooked_live = true;
                                    }
                                }
                            }
                        }
                    }

                    // 2. Patch UTF-16LE OSRELWin7.2.0_R... Il2CppString in MEM_PRIVATE heap (now + after 8s login UI init)
                    let banner = pe_scanner::format_client_version_banner("7.2.0");
                    let u16_hits_1 = pe_scanner::win32::patch_osrelwin_utf16_in_heap(&banner);
                    logger::log_async(format!(
                        "[native-bridge] UTF-16LE OSRELWin heap patch pass #1 ('{banner}'): {} hit(s) {:?}",
                        u16_hits_1.len(),
                        u16_hits_1.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>()
                    ));
                    std::thread::sleep(std::time::Duration::from_secs(8));
                    logger::log_sync("[native-bridge] starting UTF-16LE OSRELWin heap patch pass #2...");
                    let u16_hits_2 = pe_scanner::win32::patch_osrelwin_utf16_in_heap(&banner);
                    logger::log_sync(format!(
                        "[native-bridge] UTF-16LE OSRELWin heap patch pass #2 ('{banner}'): {} hit(s) {:?}",
                        u16_hits_2.len(),
                        u16_hits_2.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>()
                    ));
                }
                if let Ok(mut guard) = GLOBAL_BRIDGE.lock() {
                    if let Some(b) = guard.as_mut() {
                        b.metadata_base = Some(meta_base);
                    }
                }
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        0
    }

    #[no_mangle]
    pub extern "system" fn Initialize(a: usize, b: usize, c: usize) -> usize {
        logger::log_sync(format!(
            "[native-bridge] mhypbase::Initialize(0x{a:x}, 0x{b:x}, 0x{c:x}) -> 0"
        ));
        0
    }

    #[no_mangle]
    pub extern "system" fn DllMain(
        h_module: usize,
        ul_reason_for_call: u32,
        _lp_reserved: *mut c_void,
    ) -> i32 {
        unsafe {
            if ul_reason_for_call == DLL_PROCESS_ATTACH {
                DisableThreadLibraryCalls(h_module);
                let _ = astrolabe_proxy::init_astrolabe_chain();
                let mut env_buf = [0u8; 8];
                if GetEnvironmentVariableA(
                    b"TEYVAT_BRIDGE_LOADED\0".as_ptr(),
                    env_buf.as_mut_ptr(),
                    env_buf.len() as u32,
                ) == 0
                {
                    let _ = SetEnvironmentVariableA(
                        b"TEYVAT_BRIDGE_LOADED\0".as_ptr(),
                        b"1\0".as_ptr(),
                    );
                    let mut tid = 0u32;
                    let _ = CreateThread(
                        core::ptr::null_mut(),
                        0,
                        bridge_worker,
                        core::ptr::null_mut(),
                        0,
                        &mut tid,
                    );
                }
            } else if ul_reason_for_call == DLL_PROCESS_DETACH {
                teyvat_bridge_shutdown();
            }
        }
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_bridge_reads_writes_actors_and_applies_fall_damage() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let res = PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources");
        let mut b = NativeWorldBridge::new(&res, None);
        let slime = b.spawn_monster(
            0x0200_1430,
            20011001,
            133003429,
            1430,
            2,
            Vec3::new(2701.0, 194.5, -1663.2),
        );
        assert!(slime.max_hp > 70.0);

        let mut died = false;
        for idx in 0..15 {
            let (res, _) = b
                .on_native_player_hit(0x0800_0003, 0x0200_1430, idx % 5)
                .expect("valid hit");
            if res.died {
                died = true;
                break;
            }
        }
        assert!(died, "slime must die via direct NativeWorldBridge hits");

        let fall_res = b.on_native_fall_impact(30.0).expect("fatal fall");
        assert!(fall_res.died);
        assert_eq!(fall_res.new_hp, 0.0);
    }

    #[test]
    fn masked_aob_scanner_and_x64_detour_encode_correctly() {
        let buf = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20];
        let pat = [Some(0x48), Some(0x89), None, Some(0x24)];
        assert_eq!(pe_scanner::scan_pattern(&buf, &pat), Some(0));

        let jmp = hook::encode_abs_jump_x64(0x0000_7FF7_1234_5678);
        assert_eq!(&jmp[0..6], &[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(&jmp[6..14], &0x0000_7FF7_1234_5678u64.to_le_bytes());
    }

    #[test]
    fn il2cpp_metadata_header_and_code_registration_scanner_parse_correctly() {
        let mut meta = vec![0u8; 0x100];
        meta[0x00..0x04].copy_from_slice(&pe_scanner::IL2CPP_METADATA_MAGIC.to_le_bytes());
        meta[0x04..0x08].copy_from_slice(&24i32.to_le_bytes());
        meta[0x18..0x1C].copy_from_slice(&0xD0u32.to_le_bytes());
        meta[0x1C..0x20].copy_from_slice(&128u32.to_le_bytes());
        meta[0x30..0x34].copy_from_slice(&0xE0u32.to_le_bytes());
        meta[0x34..0x38].copy_from_slice(&50_000u32.to_le_bytes());
        meta[0xA0..0xA4].copy_from_slice(&0xF0u32.to_le_bytes());
        meta[0xA4..0xA8].copy_from_slice(&12_000u32.to_le_bytes());
        meta[0xD0..0xDC].copy_from_slice(b"FightProp\0\0\0");

        let hdr = pe_scanner::Il2CppMetadataHeader::from_bytes(&meta).expect("valid header");
        assert_eq!(hdr.version, 24);
        assert_eq!(hdr.methods_count, 50_000);
        assert_eq!(hdr.read_string(&meta, 0), Some("FightProp"));

        let mut rdata = vec![0u8; 32];
        rdata[8..16].copy_from_slice(&50_000u64.to_le_bytes());
        rdata[16..24].copy_from_slice(&0x14700_0000u64.to_le_bytes());
        let found = pe_scanner::scan_code_registration_candidates(
            &rdata,
            0x1421c_4000,
            0x146d2_b000,
            0x136d_4af0,
            Some(hdr.methods_count),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].method_pointers_count, 50_000);
        assert_eq!(found[0].method_pointers_addr, 0x14700_0000);
    }

    #[test]
    fn custom_codegen_module_window_discovers_nonstandard_offsets() {
        let base = 0x15a40_0000usize; // .upx0
        let il2cpp_base = 0x146d2_b000usize;
        let il2cpp_size = 0x136d_4af0usize;
        let mut buf = vec![0u8; 256];
        buf[0..20].copy_from_slice(b"Assembly-CSharp.dll\0");
        let name_va = (base) as u64;
        // Place moduleName pointer at offset 96, count at 96 - 8 = 88, ptrs at 96 + 24 = 120
        buf[88..92].copy_from_slice(&42_000u32.to_le_bytes());
        buf[96..104].copy_from_slice(&name_va.to_le_bytes());
        let ptrs_va = (base + 160) as u64;
        buf[120..128].copy_from_slice(&ptrs_va.to_le_bytes());
        // Populate 4 valid pointers inside il2cpp at offset 160
        for i in 0..4usize {
            let p = (il2cpp_base + 0x1000 + i * 0x40) as u64;
            buf[160 + i * 8..168 + i * 8].copy_from_slice(&p.to_le_bytes());
        }
        let vas = pe_scanner::find_string_vas(&buf, base, b"Assembly-CSharp.dll\0");
        assert_eq!(vas, vec![name_va]);
        let hits = pe_scanner::scan_codegen_module_window(
            &buf,
            base,
            &vas,
            il2cpp_base,
            il2cpp_size,
            |addr| {
                let rel = addr.checked_sub(base)?;
                if rel + 32 > buf.len() {
                    return None;
                }
                Some([
                    usize::from_le_bytes(buf[rel..rel + 8].try_into().unwrap()),
                    usize::from_le_bytes(buf[rel + 8..rel + 16].try_into().unwrap()),
                    usize::from_le_bytes(buf[rel + 16..rel + 24].try_into().unwrap()),
                    usize::from_le_bytes(buf[rel + 24..rel + 32].try_into().unwrap()),
                ])
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].count_offset_from_name, -8);
        assert_eq!(hits[0].ptrs_offset_from_name, 24);
        assert_eq!(hits[0].method_pointers_count, 42_000);
    }

    #[test]
    fn hybrid_fixed_tick_drains_main_thread_commands_and_logs_sqlite() {
        let dir = std::env::temp_dir().join(format!(
            "teyvat_bridge_tick_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("campaign.sqlite");
        {
            let store = teyvat_core::CampaignStore::open(&db_path).unwrap();
            let _ = store.create_campaign("Lumine").unwrap();
        }
        let mut bridge = bridge::NativeWorldBridge::new(&dir, Some(&db_path));
        assert!(bridge.tick_from_unity_main_thread(0.016).is_empty());
        assert!(bridge.tick_from_unity_main_thread(0.040).is_empty()); // 56ms -> tick 1
        let _ = bridge.on_native_fall_impact(18.0).expect("fall damage");
        let cmds = bridge.tick_from_unity_main_thread(0.050); // +50ms -> tick 2, drains tick 1 event
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].tick, 1);
        let persisted = bridge
            .store
            .as_ref()
            .unwrap()
            .list_event_log(bridge.campaign_id, 1)
            .unwrap();
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].tick, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_codegen_modules_table_discovers_dll_modules_with_custom_layout() {
        let base = 0x1421c_4000usize;
        let il2cpp_base = 0x146d2_b000usize;
        let il2cpp_size = 0x136d_4af0usize;
        let mut mem = vec![0u8; 4096];

        // Strings at 0x100 and 0x120
        mem[0x100..0x114].copy_from_slice(b"Assembly-CSharp.dll\0");
        mem[0x120..0x13b].copy_from_slice(b"UnityEngine.CoreModule.dll\0");

        // Method pointers table for module 0 at 0x200
        for i in 0..4usize {
            let p = (il2cpp_base + 0x2000 + i * 0x10) as u64;
            mem[0x200 + i * 8..0x208 + i * 8].copy_from_slice(&p.to_le_bytes());
        }

        // Custom CodeGenModule structs (30 modules, reusing same layout)
        // Layout: +0 count (u32), +8 ptrs, +16 moduleName
        let mod0_va = (base + 0x400) as u64;
        mem[0x400..0x404].copy_from_slice(&50_000u32.to_le_bytes());
        mem[0x408..0x410].copy_from_slice(&((base + 0x200) as u64).to_le_bytes());
        mem[0x410..0x418].copy_from_slice(&((base + 0x100) as u64).to_le_bytes());

        let mod1_va = (base + 0x480) as u64;
        mem[0x480..0x484].copy_from_slice(&2_500u32.to_le_bytes());
        mem[0x488..0x490].copy_from_slice(&((base + 0x200) as u64).to_le_bytes());
        mem[0x490..0x498].copy_from_slice(&((base + 0x120) as u64).to_le_bytes());

        // Array of 30 module pointers at 0x600
        for i in 0..30usize {
            let va = if i == 0 { mod0_va } else { mod1_va };
            mem[0x600 + i * 8..0x608 + i * 8].copy_from_slice(&va.to_le_bytes());
        }

        // CodeRegistration (count=30, array=base+0x600) at 0x800
        mem[0x800..0x808].copy_from_slice(&30u64.to_le_bytes());
        mem[0x808..0x810].copy_from_slice(&((base + 0x600) as u64).to_le_bytes());

        let tables = pe_scanner::scan_codegen_modules_table(
            &mem,
            base,
            il2cpp_base,
            il2cpp_size,
            |addr, out| {
                let Some(rel) = addr.checked_sub(base) else {
                    return 0;
                };
                if rel >= mem.len() {
                    return 0;
                }
                let n = out.len().min(mem.len() - rel);
                out[..n].copy_from_slice(&mem[rel..rel + n]);
                n
            },
        );
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].modules_count, 30);
        assert_eq!(tables[0].modules[0].module_name, "Assembly-CSharp.dll");
        assert_eq!(tables[0].modules[0].method_pointers_count, 50_000);
        assert_eq!(tables[0].modules[1].module_name, "UnityEngine.CoreModule.dll");
        assert_eq!(tables[0].modules[1].method_pointers_count, 2_500);
    }

    #[test]
    fn code_registration_v24_u32_scanner_parses_and_allows_null_slots() {
        let base = 0x1421c_4000usize;
        let il2cpp_base = 0x146d2_b000usize;
        let il2cpp_size = 0x136d_4af0usize;
        let mut mem = vec![0u8; 512];
        // Method pointers table at offset 0x100 (8 slots: 2 nulls + 6 il2cpp ptrs)
        let ptrs_va = (base + 0x100) as u64;
        for i in 2..8usize {
            let fn_va = (il2cpp_base + 0x4000 + i * 0x20) as u64;
            mem[0x100 + i * 8..0x108 + i * 8].copy_from_slice(&fn_va.to_le_bytes());
        }
        // CodeRegistration v24 at offset 0x20: u32 count = 245_000, +4 padding (non-zero!), +8 ptr
        mem[0x20..0x24].copy_from_slice(&245_000u32.to_le_bytes());
        mem[0x24..0x28].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        mem[0x28..0x30].copy_from_slice(&ptrs_va.to_le_bytes());

        let hits = pe_scanner::scan_code_registration_v24(
            &mem,
            base,
            il2cpp_base,
            il2cpp_size,
            |addr, out| {
                let Some(rel) = addr.checked_sub(base) else {
                    return 0;
                };
                if rel >= mem.len() {
                    return 0;
                }
                let n = out.len().min(mem.len() - rel);
                out[..n].copy_from_slice(&mem[rel..rel + n]);
                n
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].struct_addr, base + 0x20);
        assert_eq!(hits[0].method_pointers_count, 245_000);
        assert_eq!(hits[0].method_pointers_addr, ptrs_va as usize);
    }

    #[test]
    fn ida_aob_wildcard_scanner_finds_all_matching_prologues() {
        let mut code = vec![0x90u8; 128];
        let p1 = [
            0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC,
            0x20,
        ];
        let p2 = [
            0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC,
            0x40,
        ];
        code[16..31].copy_from_slice(&p1);
        code[80..95].copy_from_slice(&p2);
        let hits = pe_scanner::scan_aob_all(
            &code,
            0x146d2_b000,
            "48 89 5C 24 ?? 48 89 74 24 ?? 57 48 83 EC ??",
            8,
        );
        assert_eq!(hits, vec![0x146d2_b000 + 16, 0x146d2_b000 + 80]);
    }

    #[test]
    fn v24_method_definitions_cross_reference_resolves_method_index_and_token() {
        let mut meta = vec![0u8; 4096];
        // Place string table at 0x100: "\0<Module>\0SetFightProp\0ChangeLifeState\0"
        meta[0x101..0x10A].copy_from_slice(b"<Module>\0");
        meta[0x10A..0x117].copy_from_slice(b"SetFightProp\0");
        meta[0x117..0x127].copy_from_slice(b"ChangeLifeState\0");
        // MethodDefinition entry outside string table at 0x800:
        // nameIndex = 0x0A, methodIndex = 1234, token = 0x06000042
        meta[0x800..0x804].copy_from_slice(&0x0Au32.to_le_bytes());
        meta[0x818..0x81C].copy_from_slice(&1234u32.to_le_bytes());
        meta[0x820..0x824].copy_from_slice(&0x0600_0042u32.to_le_bytes());

        let (str_base, defs) = pe_scanner::scan_v24_method_definitions(
            &meta,
            &["FightProp", "LifeState", "BeingHit"],
            357_765,
        );
        assert_eq!(str_base, Some(0x100));
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].name, "SetFightProp");
        assert_eq!(defs[0].method_index, 1234);
        assert_eq!(defs[0].token, 0x0600_0042);
    }

    #[test]
    fn name_index_only_v24_resolver_and_version_banner_format_correctly() {
        let banner = pe_scanner::format_client_version_banner("7.2.0");
        assert_eq!(
            banner,
            format!("Teyvat_Chronicle_Build{}_Patch7.2.0", env!("CARGO_PKG_VERSION"))
        );

        let mut meta = vec![0u8; 4096];
        meta[0x101..0x10A].copy_from_slice(b"<Module>\0");
        meta[0x10A..0x113].copy_from_slice(b"set_text\0");
        // No 0x06xxxxxx token present, only nameIndex=0x0A at 0x900 and methodIndex=777 at 0x908
        meta[0x900..0x904].copy_from_slice(&0x0Au32.to_le_bytes());
        meta[0x908..0x90C].copy_from_slice(&777u32.to_le_bytes());
        meta[0xA00] = 0x01; // ensure scan_v24_methods_by_name_index reaches 0x900 cleanly

        let defs = pe_scanner::scan_v24_methods_by_name_index(&meta, 0x100, &["set_text"], 357_765);
        // Since 0x100..0x1000 is string table when meta is 4KB, place table at 0x800 after 16-byte gap:
        assert!(defs.is_empty());

        let mut meta2 = vec![0u8; 4096];
        meta2[0x10..0x14].copy_from_slice(&0x0Au32.to_le_bytes()); // before str_base=0x100
        meta2[0x18..0x1C].copy_from_slice(&777u32.to_le_bytes());
        meta2[0x101..0x10A].copy_from_slice(b"<Module>\0");
        meta2[0x10A..0x113].copy_from_slice(b"set_text\0");
        let defs2 =
            pe_scanner::scan_v24_methods_by_name_index(&meta2, 0x100, &["set_text"], 357_765);
        assert_eq!(defs2.len(), 1);
        assert_eq!(defs2[0].name, "set_text");
        assert_eq!(defs2[0].method_index, 777);
    }

    #[test]
    fn utf16le_il2cpp_string_patch_replaces_osrelwin_and_updates_length() {
        let orig = "OSRELWin7.2.0_R49530578_S49684090_D49419538";
        let orig_u16: Vec<u16> = orig.encode_utf16().collect();
        let mut heap = vec![0u8; 256];
        // Il2CppString.length at offset 16, chars at offset 20
        heap[16..20].copy_from_slice(&(orig_u16.len() as i32).to_le_bytes());
        for (i, ch) in orig_u16.iter().enumerate() {
            heap[20 + i * 2..22 + i * 2].copy_from_slice(&ch.to_le_bytes());
        }
        let banner = pe_scanner::format_client_version_banner("7.2.0");
        let hits = pe_scanner::patch_utf16le_il2cpp_string_in_slice(
            &mut heap,
            "OSRELWin7.2.0_R",
            &banner,
        );
        assert_eq!(hits, vec![20]);
        let new_len = i32::from_le_bytes(heap[16..20].try_into().unwrap()) as usize;
        assert_eq!(new_len, banner.encode_utf16().count());
        let decoded_u16: Vec<u16> = (0..new_len)
            .map(|i| u16::from_le_bytes([heap[20 + i * 2], heap[21 + i * 2]]))
            .collect();
        assert_eq!(String::from_utf16(&decoded_u16).unwrap(), banner);
    }

    #[test]
    fn live_method_info_scanner_resolves_method_pointer_and_name() {
        let base = 0x5000_0000usize;
        let il2cpp_base = 0x146d2_b000usize;
        let il2cpp_size = 0x136d_4af0usize;
        let mut heap = vec![0u8; 256];
        heap[128..141].copy_from_slice(b"SetFightProp\0");
        heap[0..8].copy_from_slice(&((il2cpp_base + 0x5000) as u64).to_le_bytes());
        heap[8..16].copy_from_slice(&((il2cpp_base + 0x6000) as u64).to_le_bytes());
        heap[16..24].copy_from_slice(&((base + 128) as u64).to_le_bytes());

        let hits = pe_scanner::scan_live_method_info_structs(
            &heap,
            base,
            il2cpp_base,
            il2cpp_size,
            &["FightProp", "set_text"],
            |addr, out| {
                let Some(rel) = addr.checked_sub(base) else {
                    return 0;
                };
                if rel >= heap.len() {
                    return 0;
                }
                let n = out.len().min(heap.len() - rel);
                out[..n].copy_from_slice(&heap[rel..rel + n]);
                n
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "SetFightProp");
        assert_eq!(hits[0].method_pointer, il2cpp_base + 0x5000);
    }

    #[test]
    fn rip_lea_xref_scanner_resolves_64bit_targets() {
        let code_base = 0x146d2_b000usize;
        let target = 0x142ba_8000usize;
        let mut code = vec![0x90u8; 64];
        // At offset 16: 48 8D 0D <disp32> -> lea rcx, [rip + disp32]
        let next_rip = code_base + 16 + 7;
        let disp32 = (target as isize - next_rip as isize) as i32;
        code[16] = 0x48;
        code[17] = 0x8D;
        code[18] = 0x0D; // rcx (reg=1), mod=00, rm=101
        code[19..23].copy_from_slice(&disp32.to_le_bytes());

        let xrefs = pe_scanner::scan_rip_lea_xrefs(&code, code_base, &[target], 8);
        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].insn_addr, code_base + 16);
        assert_eq!(xrefs[0].target_addr, target);
        assert_eq!(xrefs[0].reg, 1);
    }

    #[test]
    fn cluster_inspection_decodes_prologues_and_internal_calls() {
        let base = 0x1414_de1d0usize;
        let mut code = vec![0x90u8; 48];
        // 16-byte safe prologue + CALL rel32 at offset 16 -> target base + 16 + 5 + 0x100
        code[0..16].copy_from_slice(&[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83,
            0xEC, 0x48,
        ]);
        code[16] = 0xE8;
        code[17..21].copy_from_slice(&0x100i32.to_le_bytes());

        let res = pe_scanner::inspect_function_cluster(&[base], |addr, out| {
            if addr != base {
                return 0;
            }
            let n = out.len().min(code.len());
            out[..n].copy_from_slice(&code[..n]);
            n
        });
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].steal_len, Some(16));
        assert_eq!(res[0].call_targets, vec![base + 16 + 5 + 0x100]);
    }

    #[test]
    fn v72_il2cpp_class_structural_scanner_prioritizes_runtime_classes() {
        let meta_base = 0x5000_0000_000usize;
        let il2cpp_base = 0x146d2_b000usize;
        let il2cpp_size = 0x136d_4af0usize;
        let mut buf = vec![0u8; 0x1000];

        // Build synthetic runtime class "MonsterCombat" at offset 0x000
        let klass_off = 0x000usize;
        let klass_va = meta_base + klass_off;
        let name_off = 0x0f0usize;
        buf[name_off..name_off + 14].copy_from_slice(b"MonsterCombat\0");
        buf[klass_off + 0x88..klass_off + 0x90]
            .copy_from_slice(&((meta_base + name_off) as u64).to_le_bytes());

        let arr_off = 0x200usize;
        let mi_off = 0x240usize;
        buf[klass_off + 0x30..klass_off + 0x38]
            .copy_from_slice(&((meta_base + arr_off) as u64).to_le_bytes());
        buf[klass_off + 0x98..klass_off + 0xa0]
            .copy_from_slice(&((meta_base + arr_off) as u64).to_le_bytes());
        buf[arr_off..arr_off + 8].copy_from_slice(&((meta_base + mi_off) as u64).to_le_bytes());

        // 56-byte MethodInfo at mi_off
        buf[mi_off..mi_off + 8].copy_from_slice(&((il2cpp_base + 0x4000) as u64).to_le_bytes());
        buf[mi_off + 0x18..mi_off + 0x20].copy_from_slice(&0x1402_f96d0u64.to_le_bytes());
        buf[mi_off + 0x20..mi_off + 0x24].copy_from_slice(&0x1234u32.to_le_bytes());
        buf[mi_off + 0x28..mi_off + 0x30].copy_from_slice(&0x0001_0886_0000_ffffu64.to_le_bytes());

        let hits = pe_scanner::scan_v72_il2cpp_classes_in_meta(
            &buf,
            meta_base,
            il2cpp_base,
            il2cpp_size,
            &["Monster", "Combat"],
            8,
            |addr, out| {
                if addr < meta_base || addr >= meta_base + buf.len() {
                    return 0;
                }
                let rel = addr - meta_base;
                let n = out.len().min(buf.len() - rel);
                out[..n].copy_from_slice(&buf[rel..rel + n]);
                n
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].klass_addr, klass_va);
        assert_eq!(hits[0].name, "MonsterCombat");
        assert_eq!(hits[0].methods.len(), 1);
        assert_eq!(hits[0].methods[0].method_index, 0x1234);
        assert_eq!(hits[0].methods[0].params_count, 1);

        let json = pe_scanner::format_v72_manifest_json(&hits);
        assert!(json.contains("\"class_count\": 1"));
        assert!(json.contains("\"name\": \"MonsterCombat\""));
        assert!(json.contains("\"index\": \"0x1234\""));

        let parsed = pe_scanner::parse_v72_manifest_json(&json);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].klass_addr, klass_va);
        assert_eq!(parsed[0].name, "MonsterCombat");
        assert_eq!(parsed[0].methods.len(), 1);
        assert_eq!(parsed[0].methods[0].method_index, 0x1234);
        assert_eq!(parsed[0].methods[0].params_count, 1);
    }

    #[test]
    fn range_il2cpp_transfers_detects_calls_jmps_and_indirect_thunks() {
        let start = 0x141f_e0d48usize;
        let il2cpp_base = 0x146d2_b000usize;
        let il2cpp_size = 0x136d_4af0usize;
        let mut buf = vec![0x90u8; 64];
        // Direct CALL into il2cpp at offset 0
        let target_fn = il2cpp_base + 0x1234;
        let disp = (target_fn as isize - (start + 5) as isize) as i32;
        buf[0] = 0xE8;
        buf[1..5].copy_from_slice(&disp.to_le_bytes());

        // Indirect FF 25 [rip + disp32] at offset 16 pointing to slot at offset 32 holding target_fn
        buf[16] = 0xFF;
        buf[17] = 0x25;
        buf[18..22].copy_from_slice(&10i32.to_le_bytes()); // 16 + 6 + 10 = 32
        buf[32..40].copy_from_slice(&(target_fn as u64).to_le_bytes());

        let xfers = pe_scanner::scan_range_il2cpp_transfers(
            start,
            buf.len(),
            il2cpp_base,
            il2cpp_size,
            |addr, out| {
                let Some(rel) = addr.checked_sub(start) else {
                    return 0;
                };
                if rel >= buf.len() {
                    return 0;
                }
                let n = out.len().min(buf.len() - rel);
                out[..n].copy_from_slice(&buf[rel..rel + n]);
                n
            },
        );
        assert_eq!(xfers.len(), 2);
        assert_eq!(xfers[0].kind, "CALL");
        assert!(xfers[0].into_il2cpp);
        assert_eq!(xfers[1].kind, "JMP_IND");
        assert!(xfers[1].into_il2cpp);
    }

    #[test]
    fn il2cpp_class_layout_discovery_extracts_methods_and_pointers() {
        let base = 0x5000_0000usize;
        let il2cpp_base = 0x146d2_b000usize;
        let il2cpp_size = 0x136d_4af0usize;
        let mut mem = vec![0u8; 2048];

        // Strings at 0x400 and 0x420
        mem[0x400..0x409].copy_from_slice(b"set_text\0");
        mem[0x420..0x42D].copy_from_slice(b"SetFightProp\0");

        // MethodInfo #0 at 0x200: +0x00 fn_ptr, +0x10 name_ptr
        mem[0x200..0x208].copy_from_slice(&((il2cpp_base + 0x1000) as u64).to_le_bytes());
        mem[0x210..0x218].copy_from_slice(&((base + 0x400) as u64).to_le_bytes());
        // MethodInfo #1 at 0x280
        mem[0x280..0x288].copy_from_slice(&((il2cpp_base + 0x2000) as u64).to_le_bytes());
        mem[0x290..0x298].copy_from_slice(&((base + 0x420) as u64).to_le_bytes());

        // MethodInfo* array at 0x180
        mem[0x180..0x188].copy_from_slice(&((base + 0x200) as u64).to_le_bytes());
        mem[0x188..0x190].copy_from_slice(&((base + 0x280) as u64).to_le_bytes());

        // Il2CppClass at 0x00: methods at +0x98, method_count (u16=2) at +0x11C
        mem[0x98..0xA0].copy_from_slice(&((base + 0x180) as u64).to_le_bytes());
        mem[0x11C..0x11E].copy_from_slice(&2u16.to_le_bytes());

        let (layout, methods) = pe_scanner::discover_il2cpp_class_layout(
            base,
            il2cpp_base,
            il2cpp_size,
            |addr, out| {
                let Some(rel) = addr.checked_sub(base) else {
                    return 0;
                };
                if rel >= mem.len() {
                    return 0;
                }
                let n = out.len().min(mem.len() - rel);
                out[..n].copy_from_slice(&mem[rel..rel + n]);
                n
            },
        )
        .expect("discovered layout");
        assert_eq!(layout.methods_off, 0x98);
        assert_eq!(layout.mi_fn_off, 0x00);
        assert_eq!(layout.mi_name_off, 0x10);
        assert_eq!(methods.len(), 2);
        assert_eq!(methods[0].name, "set_text");
        assert_eq!(methods[1].name, "SetFightProp");
    }
}
