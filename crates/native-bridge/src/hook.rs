/// Minimal x86_64 14-byte absolute inline detour engine (`FF 25 00 00 00 00 <u64>`).

/// Size of an x86_64 absolute indirect jump (`jmp qword ptr [rip+0]`).
pub const DETOUR_SIZE: usize = 14;

/// Encode a 14-byte x86_64 absolute jump to `target_addr`.
pub fn encode_abs_jump_x64(target_addr: usize) -> [u8; DETOUR_SIZE] {
    let mut patch = [0u8; DETOUR_SIZE];
    patch[0] = 0xFF;
    patch[1] = 0x25;
    // [2..6] = 0x00000000 (rip + 0)
    patch[6..14].copy_from_slice(&(target_addr as u64).to_le_bytes());
    patch
}

/// Reversible inline hook slot storing the original 14 prologue bytes.
#[derive(Debug, Clone)]
pub struct HookSlot {
    pub target: usize,
    pub detour: usize,
    pub original: [u8; DETOUR_SIZE],
    pub installed: bool,
}

impl HookSlot {
    pub fn new(target: usize, detour: usize) -> Self {
        Self {
            target,
            detour,
            original: [0u8; DETOUR_SIZE],
            installed: false,
        }
    }

    #[cfg(target_os = "windows")]
    pub unsafe fn install(&mut self) -> Result<(), u32> {
        if self.installed || self.target == 0 || self.detour == 0 {
            return Ok(());
        }
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        extern "system" {
            fn VirtualProtect(
                lp_address: *mut core::ffi::c_void,
                dw_size: usize,
                fl_new_protect: u32,
                lpfl_old_protect: *mut u32,
            ) -> i32;
        }
        let mut old_protect = 0u32;
        if VirtualProtect(
            self.target as *mut core::ffi::c_void,
            DETOUR_SIZE,
            PAGE_EXECUTE_READWRITE,
            &mut old_protect,
        ) == 0
        {
            return Err(1);
        }
        let target_ptr = self.target as *mut u8;
        core::ptr::copy_nonoverlapping(target_ptr, self.original.as_mut_ptr(), DETOUR_SIZE);
        let jmp = encode_abs_jump_x64(self.detour);
        core::ptr::copy_nonoverlapping(jmp.as_ptr(), target_ptr, DETOUR_SIZE);
        let mut dummy = 0u32;
        let _ = VirtualProtect(
            self.target as *mut core::ffi::c_void,
            DETOUR_SIZE,
            old_protect,
            &mut dummy,
        );
        self.installed = true;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    pub unsafe fn uninstall(&mut self) {
        if !self.installed || self.target == 0 {
            return;
        }
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        extern "system" {
            fn VirtualProtect(
                lp_address: *mut core::ffi::c_void,
                dw_size: usize,
                fl_new_protect: u32,
                lpfl_old_protect: *mut u32,
            ) -> i32;
        }
        let mut old_protect = 0u32;
        if VirtualProtect(
            self.target as *mut core::ffi::c_void,
            DETOUR_SIZE,
            PAGE_EXECUTE_READWRITE,
            &mut old_protect,
        ) != 0
        {
            core::ptr::copy_nonoverlapping(
                self.original.as_ptr(),
                self.target as *mut u8,
                DETOUR_SIZE,
            );
            let mut dummy = 0u32;
            let _ = VirtualProtect(
                self.target as *mut core::ffi::c_void,
                DETOUR_SIZE,
                old_protect,
                &mut dummy,
            );
            self.installed = false;
        }
    }
}

/// Safe PE Import Address Table (IAT) pointer-swap hook for `x86_64` Windows modules.
/// Returns the original function pointer on success.
#[cfg(target_os = "windows")]
pub unsafe fn install_iat_hook(
    module_base: usize,
    target_dll: &str,
    target_fn: &str,
    detour: usize,
) -> Option<usize> {
    if module_base == 0 || detour == 0 {
        return None;
    }
    const PAGE_READWRITE: u32 = 0x04;
    extern "system" {
        fn VirtualProtect(
            lp_address: *mut core::ffi::c_void,
            dw_size: usize,
            fl_new_protect: u32,
            lpfl_old_protect: *mut u32,
        ) -> i32;
    }
    let dos = module_base as *const u8;
    if *dos != b'M' || *dos.add(1) != b'Z' {
        return None;
    }
    let e_lfanew = *(dos.add(0x3C) as *const u32) as usize;
    let nt = dos.add(e_lfanew);
    if *nt != b'P' || *nt.add(1) != b'E' {
        return None;
    }
    // OptionalHeader64 DataDirectory[1] (Import Table) is at NT + 0x18 + 0x78 = NT + 0x90
    let import_rva = *(nt.add(0x90) as *const u32) as usize;
    let import_size = *(nt.add(0x94) as *const u32) as usize;
    if import_rva == 0 || import_size < 20 {
        return None;
    }
    let mut desc = (module_base + import_rva) as *const u32;
    loop {
        let orig_first_thunk = *desc as usize;
        let name_rva = *desc.add(3) as usize;
        let first_thunk = *desc.add(4) as usize;
        if name_rva == 0 && first_thunk == 0 {
            break;
        }
        let dll_cstr = (module_base + name_rva) as *const u8;
        let mut len = 0usize;
        while *dll_cstr.add(len) != 0 && len < 128 {
            len += 1;
        }
        let dll_name = core::str::from_utf8(core::slice::from_raw_parts(dll_cstr, len)).ok();
        if dll_name.is_some_and(|n| n.eq_ignore_ascii_case(target_dll)) {
            let mut thunk_orig = if orig_first_thunk != 0 {
                (module_base + orig_first_thunk) as *const usize
            } else {
                (module_base + first_thunk) as *const usize
            };
            let mut thunk_iat = (module_base + first_thunk) as *mut usize;
            while *thunk_orig != 0 && *thunk_iat != 0 {
                let entry = *thunk_orig;
                // Ignore ordinal imports (bit 63 set)
                if (entry & (1usize << 63)) == 0 {
                    let hint_name = (module_base + entry + 2) as *const u8;
                    let mut flen = 0usize;
                    while *hint_name.add(flen) != 0 && flen < 128 {
                        flen += 1;
                    }
                    if let Ok(fname) =
                        core::str::from_utf8(core::slice::from_raw_parts(hint_name, flen))
                    {
                        if fname == target_fn {
                            let orig_fn = *thunk_iat;
                            let mut old_prot = 0u32;
                            if VirtualProtect(
                                thunk_iat as *mut core::ffi::c_void,
                                8,
                                PAGE_READWRITE,
                                &mut old_prot,
                            ) != 0
                            {
                                *thunk_iat = detour;
                                let mut dummy = 0u32;
                                let _ = VirtualProtect(
                                    thunk_iat as *mut core::ffi::c_void,
                                    8,
                                    old_prot,
                                    &mut dummy,
                                );
                                return Some(orig_fn);
                            }
                        }
                    }
                }
                thunk_orig = thunk_orig.add(1);
                thunk_iat = thunk_iat.add(1);
            }
        }
        desc = desc.add(5);
    }
    None
}

/// Safe x86_64 trampoline-backed inline detour for prologues without RIP-relative operands
/// (e.g. `48 89 5C 24 ?? 48 89 74 24 ?? 57 48 83 EC ??` = 15 bytes).
#[cfg(target_os = "windows")]
pub struct TrampolineHook {
    pub slot: HookSlot,
    pub trampoline: usize,
}

#[cfg(target_os = "windows")]
impl TrampolineHook {
    /// Install a detour at `target` stealing `steal_len` (`>= 14`) bytes into an executable
    /// trampoline allocated via `VirtualAlloc(PAGE_EXECUTE_READWRITE)`.
    ///
    /// # Safety
    /// `target` must point to a valid function prologue whose first `steal_len` bytes contain
    /// no RIP-relative instructions.
    pub unsafe fn install(target: usize, detour: usize, steal_len: usize) -> Option<Self> {
        if target == 0 || detour == 0 || steal_len < DETOUR_SIZE || steal_len > 32 {
            return None;
        }
        const MEM_COMMIT_RESERVE: u32 = 0x3000;
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        extern "system" {
            fn VirtualAlloc(
                lp_address: *mut core::ffi::c_void,
                dw_size: usize,
                fl_allocation_type: u32,
                fl_protect: u32,
            ) -> *mut u8;
            fn VirtualProtect(
                lp_address: *mut core::ffi::c_void,
                dw_size: usize,
                fl_new_protect: u32,
                lpfl_old_protect: *mut u32,
            ) -> i32;
        }
        let tramp = VirtualAlloc(
            core::ptr::null_mut(),
            steal_len + DETOUR_SIZE,
            MEM_COMMIT_RESERVE,
            PAGE_EXECUTE_READWRITE,
        );
        if tramp.is_null() {
            return None;
        }
        core::ptr::copy_nonoverlapping(target as *const u8, tramp, steal_len);
        let back_jmp = encode_abs_jump_x64(target + steal_len);
        core::ptr::copy_nonoverlapping(back_jmp.as_ptr(), tramp.add(steal_len), DETOUR_SIZE);

        Self::patch_target_with_trampoline(target, detour, steal_len, tramp as usize)
    }

    /// Install a detour at `target` using `build_relocated_trampoline` (supports SSE prologues
    /// and IL2CPP static-init guard relocation `80 3d <disp32> <imm8>`).
    pub unsafe fn install_relocated(target: usize, detour: usize) -> Option<Self> {
        if target == 0 || detour == 0 {
            return None;
        }
        const MEM_COMMIT_RESERVE: u32 = 0x3000;
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        extern "system" {
            fn VirtualAlloc(
                lp_address: *mut core::ffi::c_void,
                dw_size: usize,
                fl_allocation_type: u32,
                fl_protect: u32,
            ) -> *mut u8;
        }
        let code = core::slice::from_raw_parts(target as *const u8, 32);
        let (steal_len, prefix) = build_relocated_trampoline(target, code)?;
        let tramp = VirtualAlloc(
            core::ptr::null_mut(),
            prefix.len() + DETOUR_SIZE,
            MEM_COMMIT_RESERVE,
            PAGE_EXECUTE_READWRITE,
        );
        if tramp.is_null() {
            return None;
        }
        core::ptr::copy_nonoverlapping(prefix.as_ptr(), tramp, prefix.len());
        let back_jmp = encode_abs_jump_x64(target + steal_len);
        core::ptr::copy_nonoverlapping(back_jmp.as_ptr(), tramp.add(prefix.len()), DETOUR_SIZE);

        Self::patch_target_with_trampoline(target, detour, steal_len, tramp as usize)
    }

    unsafe fn patch_target_with_trampoline(
        target: usize,
        detour: usize,
        steal_len: usize,
        tramp_addr: usize,
    ) -> Option<Self> {
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        extern "system" {
            fn VirtualProtect(
                lp_address: *mut core::ffi::c_void,
                dw_size: usize,
                fl_new_protect: u32,
                lpfl_old_protect: *mut u32,
            ) -> i32;
        }
        let mut old_prot = 0u32;
        if VirtualProtect(
            target as *mut core::ffi::c_void,
            steal_len,
            PAGE_EXECUTE_READWRITE,
            &mut old_prot,
        ) == 0
        {
            return None;
        }
        let mut slot = HookSlot::new(target, detour);
        core::ptr::copy_nonoverlapping(target as *const u8, slot.original.as_mut_ptr(), DETOUR_SIZE);
        let fwd_jmp = encode_abs_jump_x64(detour);
        core::ptr::copy_nonoverlapping(fwd_jmp.as_ptr(), target as *mut u8, DETOUR_SIZE);
        for i in DETOUR_SIZE..steal_len {
            *((target + i) as *mut u8) = 0x90; // NOP pad
        }
        let mut dummy = 0u32;
        let _ = VirtualProtect(
            target as *mut core::ffi::c_void,
            steal_len,
            old_prot,
            &mut dummy,
        );
        slot.installed = true;
        Some(Self {
            slot,
            trampoline: tramp_addr,
        })
    }
}

fn modrm_tail_len(code: &[u8], modrm_off: usize) -> Option<(usize, bool)> {
    let modrm = *code.get(modrm_off)?;
    let md = modrm >> 6;
    let rm = modrm & 7;
    let is_rip_rel = md == 0 && rm == 5;
    let sib = usize::from(md != 3 && rm == 4);
    if sib == 1 && modrm_off + 1 >= code.len() {
        return None;
    }
    let disp = match md {
        0 => 0,
        1 => 1,
        2 => 4,
        _ => 0,
    };
    Some((1 + sib + disp, is_rip_rel))
}

fn decode_non_reloc_insn_len(code: &[u8], off: usize) -> Option<(usize, bool)> {
    let b0 = *code.get(off)?;
    match b0 {
        0x50..=0x5F | 0x90 => Some((1, false)),
        0xB8..=0xBF => Some((5, false)),
        // SSE/scalar-FP prefix (66 / F2 / F3) + optional REX + 0F (movaps/movups/movss/movsd/movzx)
        0x66 | 0xF2 | 0xF3 => {
            let mut cur = off + 1;
            if matches!(code.get(cur), Some(0x40..=0x4F)) {
                cur += 1;
            }
            if *code.get(cur)? != 0x0F {
                return None;
            }
            let op2 = *code.get(cur + 1)?;
            if !matches!(op2, 0x10 | 0x11 | 0x28 | 0x29 | 0xB6 | 0xB7) {
                return None;
            }
            let (tail, rip_rel) = modrm_tail_len(code, cur + 2)?;
            Some(((cur + 2 - off) + tail, rip_rel))
        }
        // Two-byte 0F (movaps/movups/movzx) without prefix
        0x0F => {
            let op2 = *code.get(off + 1)?;
            if !matches!(op2, 0x10 | 0x11 | 0x28 | 0x29 | 0xB6 | 0xB7) {
                return None;
            }
            let (tail, rip_rel) = modrm_tail_len(code, off + 2)?;
            Some((2 + tail, rip_rel))
        }
        // REX prefix (0x40..=0x4F)
        0x40..=0x4F => {
            let op = *code.get(off + 1)?;
            match op {
                0x50..=0x5F => Some((2, false)),
                0xB8..=0xBF => Some((6, false)),
                0x0F => {
                    let op2 = *code.get(off + 2)?;
                    if !matches!(op2, 0x10 | 0x11 | 0x28 | 0x29 | 0xB6 | 0xB7) {
                        return None;
                    }
                    let (tail, rip_rel) = modrm_tail_len(code, off + 3)?;
                    Some((3 + tail, rip_rel))
                }
                0x83 => {
                    let (tail, rip_rel) = modrm_tail_len(code, off + 2)?;
                    Some((2 + tail + 1, rip_rel))
                }
                0x81 | 0xC7 => {
                    let (tail, rip_rel) = modrm_tail_len(code, off + 2)?;
                    Some((2 + tail + 4, rip_rel))
                }
                0x89 | 0x8B | 0x8D | 0x31 | 0x33 | 0x85 | 0x39 | 0x3B => {
                    let (tail, rip_rel) = modrm_tail_len(code, off + 2)?;
                    Some((2 + tail, rip_rel))
                }
                _ => None,
            }
        }
        // 32-bit mov/xor/test/sub reg, r/m32 without REX
        0x89 | 0x8B | 0x31 | 0x33 | 0x85 | 0x83 => {
            let (tail, rip_rel) = modrm_tail_len(code, off + 1)?;
            let imm = usize::from(b0 == 0x83);
            Some((1 + tail + imm, rip_rel))
        }
        _ => None,
    }
}

/// Decode common x86_64 prologue instructions to find the smallest instruction boundary `>= DETOUR_SIZE` (14)
/// without splitting an instruction or relocating any RIP-relative branch/memory operand.
pub fn compute_safe_steal_len(code: &[u8]) -> Option<usize> {
    let mut off = 0usize;
    while off < DETOUR_SIZE {
        let (step, rip_rel) = decode_non_reloc_insn_len(code, off)?;
        if rip_rel || off + step > code.len() {
            return None;
        }
        off += step;
    }
    if off <= 32 {
        Some(off)
    } else {
        None
    }
}

/// Decode prologue instructions up to `>= DETOUR_SIZE` (14) bytes and relocate IL2CPP's
/// `cmp byte ptr [rip+disp32], imm8` (`80 3D <disp32> <imm8>`) into a register- and
/// flag-preserving absolute sequence (`push rax; mov rax, abs; cmp byte ptr [rax], imm8; pop rax`).
pub fn build_relocated_trampoline(target: usize, code: &[u8]) -> Option<(usize, Vec<u8>)> {
    let mut off = 0usize;
    let mut out = Vec::with_capacity(40);
    while off < DETOUR_SIZE {
        if off + 7 <= code.len() && code[off] == 0x80 && code[off + 1] == 0x3D {
            let disp = i32::from_le_bytes([
                code[off + 2],
                code[off + 3],
                code[off + 4],
                code[off + 5],
            ]);
            let imm8 = code[off + 6];
            let next_rip = target.wrapping_add(off + 7);
            let abs_addr = (next_rip as isize).wrapping_add(disp as isize) as u64;
            out.push(0x50); // push rax
            out.extend_from_slice(&[0x48, 0xB8]); // mov rax, imm64
            out.extend_from_slice(&abs_addr.to_le_bytes());
            out.extend_from_slice(&[0x80, 0x38, imm8]); // cmp byte ptr [rax], imm8
            out.push(0x58); // pop rax
            off += 7;
            continue;
        }
        let (step, rip_rel) = decode_non_reloc_insn_len(code, off)?;
        if rip_rel || off + step > code.len() {
            return None;
        }
        out.extend_from_slice(&code[off..off + step]);
        off += step;
    }
    if off <= 32 {
        Some((off, out))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_x64_prologue_boundary_decoder_handles_common_prologues_and_rejects_rip_rel() {
        // push rbp; push r15; push r14; push rdi; push rsi; push rbx; sub rsp, 0x38 (14 bytes)
        let llvm_prologue = [
            0x55, 0x41, 0x57, 0x41, 0x56, 0x57, 0x56, 0x53, 0x48, 0x83, 0xEC, 0x38, 0x48, 0x89,
            0xCE,
        ];
        assert_eq!(compute_safe_steal_len(&llvm_prologue), Some(15));

        // SSE prologue from MonoCombatBars[45] (0x153f03700):
        // push rsi; push rdi; sub rsp, 0x38; movaps [rsp+0x20], xmm6; movaps xmm6, xmm1
        let sse_prologue = [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x0F, 0x29, 0x74, 0x24, 0x20, 0x0F, 0x28, 0xF1,
            0x48, 0x89,
        ];
        assert_eq!(compute_safe_steal_len(&sse_prologue), Some(14));

        // Reject RIP-relative mov rax, [rip + disp32] (48 8B 05 xx xx xx xx)
        let rip_rel = [
            0x55, 0x48, 0x89, 0xE5, 0x48, 0x8B, 0x05, 0x10, 0x20, 0x30, 0x00, 0x48, 0x83, 0xEC,
            0x20,
        ];
        assert_eq!(compute_safe_steal_len(&rip_rel), None);
    }

    #[test]
    fn relocated_trampoline_rewrites_il2cpp_static_init_guard() {
        // Real 17-byte MonoCombatBars[1] prologue (0x153f00490):
        // sub rsp, 0x28; mov r8d, edx; mov rdx, rcx; cmp byte ptr [rip - 0xe6b536a], 0
        let target: usize = 0x153f00490;
        let code = [
            0x48, 0x83, 0xEC, 0x28, 0x41, 0x89, 0xD0, 0x48, 0x89, 0xCA, 0x80, 0x3D, 0x96, 0xAC,
            0x94, 0xF1, 0x00, 0x75, 0x10,
        ];
        let (steal_len, tramp) = build_relocated_trampoline(target, &code).expect("relocated");
        assert_eq!(steal_len, 17);
        assert_eq!(&tramp[..10], &code[..10]);
        // push rax; mov rax, abs; cmp byte ptr [rax], 0; pop rax
        assert_eq!(tramp[10], 0x50);
        assert_eq!(&tramp[11..13], &[0x48, 0xB8]);
        let abs_addr = u64::from_le_bytes(tramp[13..21].try_into().unwrap());
        let expected_abs = (target as isize + 17 + (-0x0e6b_536ai32) as isize) as u64;
        assert_eq!(abs_addr, expected_abs);
        assert_eq!(&tramp[21..25], &[0x80, 0x38, 0x00, 0x58]);
    }
}
