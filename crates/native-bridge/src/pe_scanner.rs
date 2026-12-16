/// Runtime PE section, IL2CPP metadata header (`0xFAB11BAF` + structural fallback), and AOB scanner.

/// Standard Unity IL2CPP decrypted `global-metadata.dat` header magic (`sanity`).
pub const IL2CPP_METADATA_MAGIC: u32 = 0xFAB1_1BAF;

/// Discovered PE section bounds in process memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeSectionInfo {
    pub name: String,
    pub base: usize,
    pub size: usize,
    pub executable: bool,
}

/// Parsed fields from `Il2CppGlobalMetadataHeader` (IL2CPP v24–v29).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Il2CppMetadataHeader {
    pub sanity: u32,
    pub version: i32,
    pub string_offset: u32,
    pub string_count: u32,
    pub methods_offset: u32,
    pub methods_count: u32,
    pub type_definitions_offset: u32,
    pub type_definitions_count: u32,
}

impl Il2CppMetadataHeader {
    /// Parse an `Il2CppGlobalMetadataHeader` from a byte slice (`>= 0xA8` bytes).
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 0xA8 {
            return None;
        }
        let u32_at = |off: usize| -> u32 {
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };
        let i32_at = |off: usize| -> i32 {
            i32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };
        let sanity = u32_at(0x00);
        let version = i32_at(0x04);
        if sanity != IL2CPP_METADATA_MAGIC || !(20..=32).contains(&version) {
            return None;
        }
        Some(Self {
            sanity,
            version,
            string_offset: u32_at(0x18),
            string_count: u32_at(0x1C),
            methods_offset: u32_at(0x30),
            methods_count: u32_at(0x34),
            type_definitions_offset: u32_at(0xA0),
            type_definitions_count: u32_at(0xA4),
        })
    }

    /// Read a NUL-terminated string from the metadata string table at `string_index`.
    pub fn read_string<'a>(&self, meta: &'a [u8], string_index: u32) -> Option<&'a str> {
        let start = self.string_offset.checked_add(string_index)? as usize;
        if start >= meta.len() {
            return None;
        }
        let rest = &meta[start..];
        let len = rest.iter().position(|&b| b == 0)?;
        std::str::from_utf8(&rest[..len]).ok()
    }
}

/// Candidate `Il2CppCodeRegistration` match in `.rdata`/`.data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeRegistrationMatch {
    pub struct_addr: usize,
    pub method_pointers_count: usize,
    pub method_pointers_addr: usize,
}

/// Structural IL2CPP metadata detection result in RAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataMatchKind {
    MagicHeader,
    StructuralStrings,
}

/// Check if a memory region contains IL2CPP structural assembly/namespace strings.
pub fn has_structural_il2cpp_strings(buf: &[u8]) -> bool {
    const MARKERS: [&[u8]; 3] = [
        b"Assembly-CSharp.dll",
        b"UnityEngine.CoreModule.dll",
        b"MoleMole",
    ];
    let mut hits = 0usize;
    for marker in MARKERS {
        if buf.windows(marker.len()).any(|w| w == marker) {
            hits += 1;
        }
    }
    hits >= 2
}

/// Scan a data slice (`.rdata`/`.data`) for an `Il2CppCodeRegistration`-like pair
/// `(methodPointersCount: u64, methodPointers: *const usize)` where `count` is in `[50_000, 2_000_000]`
/// and `ptr` points inside `[il2cpp_base .. il2cpp_base + il2cpp_size]` (or `.rdata` table of pointers into `il2cpp`).
pub fn scan_code_registration_candidates(
    data: &[u8],
    data_base: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    expected_methods_count: Option<u32>,
) -> Vec<CodeRegistrationMatch> {
    let mut matches = Vec::new();
    if data.len() < 16 {
        return matches;
    }
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    let data_end = data_base.saturating_add(data.len());
    for off in (0..=data.len() - 16).step_by(8) {
        let count = u64::from_le_bytes(data[off..off + 8].try_into().unwrap()) as usize;
        let ptr = u64::from_le_bytes(data[off + 8..off + 16].try_into().unwrap()) as usize;
        let count_ok = match expected_methods_count {
            Some(exp) if exp > 0 => count == exp as usize,
            _ => (50_000..=2_000_000).contains(&count),
        };
        let ptr_in_il2cpp = ptr >= il2cpp_base && ptr < il2cpp_end;
        let ptr_in_rdata_to_il2cpp = if ptr >= data_base
            && ptr.checked_add(32).is_some_and(|end| end <= data_end)
        {
            let rel = ptr - data_base;
            let p0 = u64::from_le_bytes(data[rel..rel + 8].try_into().unwrap()) as usize;
            let p1 = u64::from_le_bytes(data[rel + 8..rel + 16].try_into().unwrap()) as usize;
            (p0 >= il2cpp_base && p0 < il2cpp_end) && (p1 >= il2cpp_base && p1 < il2cpp_end)
        } else {
            false
        };
        if count_ok && (ptr_in_il2cpp || ptr_in_rdata_to_il2cpp) {
            matches.push(CodeRegistrationMatch {
                struct_addr: data_base + off,
                method_pointers_count: count,
                method_pointers_addr: ptr,
            });
            if matches.len() >= 8 {
                break;
            }
        }
    }
    matches
}


/// Scan `data` (`data_base`) for IL2CPP v24 `Il2CppCodeRegistration` (`u32 methodPointersCount`
/// in `150_000..=600_000` followed at `+4` or `+8` by `methodPointers: u64`), validating 8
/// consecutive pointer slots against `[il2cpp_base .. il2cpp_base + il2cpp_size]` (allowing `0`
/// for abstract/generic slots, requiring at least 4 valid `il2cpp` pointers and 0 invalid non-zero pointers).
pub fn scan_code_registration_v24<F>(
    data: &[u8],
    data_base: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    read_bytes: F,
) -> Vec<CodeRegistrationMatch>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    let mut matches = Vec::new();
    if data.len() < 16 {
        return matches;
    }
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    for off in (0..=data.len() - 16).step_by(4) {
        let count = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        if !(150_000..=600_000).contains(&count) {
            continue;
        }
        for ptr_delta in [4usize, 8usize] {
            if off + ptr_delta + 8 > data.len() {
                continue;
            }
            let ptr = u64::from_le_bytes(
                data[off + ptr_delta..off + ptr_delta + 8]
                    .try_into()
                    .unwrap(),
            ) as usize;
            if ptr < 0x1_0000 {
                continue;
            }
            let mut probe = [0u8; 64];
            if read_bytes(ptr, &mut probe) != 64 {
                continue;
            }
            let mut valid = 0usize;
            let mut invalid = 0usize;
            for i in 0..8 {
                let p = u64::from_le_bytes(probe[i * 8..i * 8 + 8].try_into().unwrap()) as usize;
                if p == 0 {
                    continue;
                }
                if p >= il2cpp_base && p < il2cpp_end {
                    valid += 1;
                } else {
                    invalid += 1;
                    break;
                }
            }
            if invalid == 0 && valid >= 4 {
                matches.push(CodeRegistrationMatch {
                    struct_addr: data_base + off,
                    method_pointers_count: count,
                    method_pointers_addr: ptr,
                });
                if matches.len() >= 16 {
                    return matches;
                }
            }
        }
    }
    matches
}


/// Parse an IDA-style hex AOB pattern (`"48 89 5C 24 ??"`) into `Vec<Option<u8>>`.
pub fn parse_ida_pattern(pat: &str) -> Vec<Option<u8>> {
    pat.split_whitespace()
        .filter_map(|tok| {
            if tok == "?" || tok == "??" {
                Some(None)
            } else {
                u8::from_str_radix(tok, 16).ok().map(Some)
            }
        })
        .collect()
}

/// Find up to `max_hits` virtual addresses matching an IDA-style wildcard AOB pattern.
pub fn scan_aob_all(haystack: &[u8], base_addr: usize, pat: &str, max_hits: usize) -> Vec<usize> {
    let parsed = parse_ida_pattern(pat);
    if parsed.is_empty() || haystack.len() < parsed.len() || max_hits == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut pos = 0usize;
    while pos + parsed.len() <= haystack.len() {
        if let Some(rel) = scan_pattern(&haystack[pos..], &parsed) {
            let abs_off = pos + rel;
            hits.push(base_addr + abs_off);
            if hits.len() >= max_hits {
                break;
            }
            pos = abs_off + 1;
        } else {
            break;
        }
    }
    hits
}

/// Discovered `LEA reg, [RIP + disp32]` (`48 8D` / `4C 8D`) cross-reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RipXrefMatch {
    pub insn_addr: usize,
    pub target_addr: usize,
    pub reg: u8,
}

/// Scan executable bytes (`code_base`) for `LEA reg, [RIP + disp32]` (`48 8D` / `4C 8D`, ModRM `05/0D/15/1D/25/2D/35/3D`)
/// pointing to any address in `targets`.
pub fn scan_rip_lea_xrefs(
    code: &[u8],
    code_base: usize,
    targets: &[usize],
    max_total_hits: usize,
) -> Vec<RipXrefMatch> {
    let mut hits = Vec::new();
    if code.len() < 7 || targets.is_empty() || max_total_hits == 0 {
        return hits;
    }
    for off in 0..=code.len() - 7 {
        let rex = code[off];
        if (rex != 0x48 && rex != 0x4C) || code[off + 1] != 0x8D {
            continue;
        }
        let modrm = code[off + 2];
        if (modrm & 0xC7) != 0x05 {
            continue;
        }
        let disp32 = i32::from_le_bytes(code[off + 3..off + 7].try_into().unwrap());
        let next_rip = code_base + off + 7;
        let eff = next_rip.wrapping_add_signed(disp32 as isize);
        if targets.contains(&eff) {
            hits.push(RipXrefMatch {
                insn_addr: code_base + off,
                target_addr: eff,
                reg: ((modrm >> 3) & 7) + if rex == 0x4C { 8 } else { 0 },
            });
            if hits.len() >= max_total_hits {
                break;
            }
        }
    }
    hits
}

/// Prologue & internal `CALL`/`JMP rel32` inspection for a candidate wrapper function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterFnInspection {
    pub addr: usize,
    pub bytes: Vec<u8>,
    pub steal_len: Option<usize>,
    pub call_targets: Vec<usize>,
    pub jmp_targets: Vec<usize>,
}

/// Read up to 48 bytes at each address in `addrs`, compute safe trampoline steal length,
/// and extract internal `CALL` (`0xE8`) / `JMP` (`0xE9`) `rel32` targets.
pub fn inspect_function_cluster<F>(addrs: &[usize], read_bytes: F) -> Vec<ClusterFnInspection>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    let mut out = Vec::new();
    for &addr in addrs {
        let mut buf = [0u8; 48];
        let n = read_bytes(addr, &mut buf);
        let slice = &buf[..n];
        let steal_len = crate::hook::compute_safe_steal_len(slice);
        let mut call_targets = Vec::new();
        let mut jmp_targets = Vec::new();
        for i in 0..slice.len().saturating_sub(5) {
            if slice[i] == 0xE8 || slice[i] == 0xE9 {
                let disp = i32::from_le_bytes(slice[i + 1..i + 5].try_into().unwrap());
                let target = (addr + i + 5).wrapping_add_signed(disp as isize);
                if slice[i] == 0xE8 {
                    call_targets.push(target);
                } else {
                    jmp_targets.push(target);
                }
            }
        }
        out.push(ClusterFnInspection {
            addr,
            bytes: slice.to_vec(),
            steal_len,
            call_targets,
            jmp_targets,
        });
    }
    out
}

/// Discovered `CALL`/`JMP rel32` or `FF 25 [rip+disp32]` transfer inside a `.text` range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeTransferMatch {
    pub insn_addr: usize,
    pub kind: &'static str,
    pub target_addr: usize,
    pub into_il2cpp: bool,
}

/// Scan `[start_addr .. start_addr + len]` for `CALL` (`E8`), `JMP` (`E9`), and `FF 25 [rip+disp32]`
/// indirect jumps, flagging targets inside `[il2cpp_base .. il2cpp_base + il2cpp_size]`.
pub fn scan_range_il2cpp_transfers<F>(
    start_addr: usize,
    len: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    read_bytes: F,
) -> Vec<RangeTransferMatch>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    let mut buf = vec![0u8; len];
    let n = read_bytes(start_addr, &mut buf);
    let slice = &buf[..n];
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    let mut out = Vec::new();
    for i in 0..slice.len().saturating_sub(6) {
        if slice[i] == 0xE8 || slice[i] == 0xE9 {
            let disp = i32::from_le_bytes(slice[i + 1..i + 5].try_into().unwrap());
            let target = (start_addr + i + 5).wrapping_add_signed(disp as isize);
            let into_il2cpp = target >= il2cpp_base && target < il2cpp_end;
            out.push(RangeTransferMatch {
                insn_addr: start_addr + i,
                kind: if slice[i] == 0xE8 { "CALL" } else { "JMP" },
                target_addr: target,
                into_il2cpp,
            });
        } else if slice[i] == 0xFF && slice[i + 1] == 0x25 {
            let disp = i32::from_le_bytes(slice[i + 2..i + 6].try_into().unwrap());
            let slot = (start_addr + i + 6).wrapping_add_signed(disp as isize);
            let mut pbuf = [0u8; 8];
            let target = if read_bytes(slot, &mut pbuf) == 8 {
                usize::from_le_bytes(pbuf)
            } else {
                0
            };
            let into_il2cpp = target >= il2cpp_base && target < il2cpp_end;
            out.push(RangeTransferMatch {
                insn_addr: start_addr + i,
                kind: "JMP_IND",
                target_addr: target,
                into_il2cpp,
            });
        }
    }
    out
}

/// Custom miHoYo `Il2CppCodeGenModule` layout discovered via `±64 bytes` window inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomCodeGenModuleMatch {
    pub struct_addr: usize,
    pub name_slot_addr: usize,
    pub count_offset_from_name: isize,
    pub ptrs_offset_from_name: isize,
    pub method_pointers_count: usize,
    pub method_pointers_addr: usize,
    pub sample_ptrs: [usize; 4],
}

/// Find all virtual addresses of `needle` inside `data` starting at `data_base`.
pub fn find_string_vas(data: &[u8], data_base: usize, needle: &[u8]) -> Vec<u64> {
    if needle.is_empty() || data.len() < needle.len() {
        return Vec::new();
    }
    data.windows(needle.len())
        .enumerate()
        .filter_map(|(i, w)| (w == needle).then_some((data_base + i) as u64))
        .collect()
}

/// Scan `data` (`data_base`) for pointers to any VA in `name_vas`, then inspect a `±64 bytes`
/// window around each hit to locate `(methodPointerCount: u32, methodPointers: *const usize)`
/// regardless of custom miHoYo field ordering.
pub fn scan_codegen_module_window<F>(
    data: &[u8],
    data_base: usize,
    name_vas: &[u64],
    il2cpp_base: usize,
    il2cpp_size: usize,
    read_ptr_quad: F,
) -> Vec<CustomCodeGenModuleMatch>
where
    F: Fn(usize) -> Option<[usize; 4]>,
{
    let mut matches = Vec::new();
    if data.len() < 16 || name_vas.is_empty() {
        return matches;
    }
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    for off in (0..=data.len() - 8).step_by(8) {
        let val = u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
        if !name_vas.contains(&val) {
            continue;
        }
        let win_start = off.saturating_sub(64);
        let win_end = (off + 64).min(data.len().saturating_sub(8));
        // Scan 4-byte aligned candidate counts and 8-byte aligned candidate pointer arrays
        'hit: for c_off in (win_start..=win_end).step_by(4) {
            let count = u32::from_le_bytes(data[c_off..c_off + 4].try_into().unwrap()) as usize;
            if !(10..=1_000_000).contains(&count) {
                continue;
            }
            for p_off in (win_start..=win_end).step_by(8) {
                if p_off == off {
                    continue;
                }
                let ptrs = u64::from_le_bytes(data[p_off..p_off + 8].try_into().unwrap()) as usize;
                if ptrs < 0x1_0000 {
                    continue;
                }
                if let Some(quad) = read_ptr_quad(ptrs) {
                    if quad[0] >= il2cpp_base
                        && quad[0] < il2cpp_end
                        && quad[1] >= il2cpp_base
                        && quad[1] < il2cpp_end
                    {
                        matches.push(CustomCodeGenModuleMatch {
                            struct_addr: data_base + win_start,
                            name_slot_addr: data_base + off,
                            count_offset_from_name: (c_off as isize) - (off as isize),
                            ptrs_offset_from_name: (p_off as isize) - (off as isize),
                            method_pointers_count: count,
                            method_pointers_addr: ptrs,
                            sample_ptrs: quad,
                        });
                        if matches.len() >= 8 {
                            return matches;
                        }
                        break 'hit;
                    }
                }
            }
        }
    }
    matches
}

/// Discovered field offsets inside `Il2CppClass` and `MethodInfo` for the target IL2CPP build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Il2CppClassLayout {
    pub methods_off: usize,
    pub method_count_off: Option<usize>,
    pub mi_fn_off: usize,
    pub mi_name_off: usize,
}

/// Extracted method entry from a live `Il2CppClass*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMethodEntry {
    pub method_info_addr: usize,
    pub method_pointer: usize,
    pub name: String,
}

fn read_ascii_ident<F>(addr: usize, read_bytes: &F) -> Option<String>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    if addr < 0x1_0000 {
        return None;
    }
    let mut sbuf = [0u8; 96];
    let sn = read_bytes(addr, &mut sbuf);
    if sn < 2 {
        return None;
    }
    let nul = sbuf[..sn].iter().position(|&b| b == 0)?;
    if !(2..=80).contains(&nul) {
        return None;
    }
    if !sbuf[..nul]
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'<' || b == b'>')
    {
        return None;
    }
    core::str::from_utf8(&sbuf[..nul]).ok().map(|s| s.to_string())
}

/// Inspect a live `Il2CppClass*` (`0..=320` bytes) to auto-discover `Il2CppClass.methods`,
/// `method_count`, `MethodInfo.methodPointer`, and `MethodInfo.name` offsets.
pub fn discover_il2cpp_class_layout<F>(
    klass_addr: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    read_bytes: F,
) -> Option<(Il2CppClassLayout, Vec<ClassMethodEntry>)>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    if klass_addr < 0x1_0000 {
        return None;
    }
    let mut kbuf = [0u8; 320];
    let kn = read_bytes(klass_addr, &mut kbuf);
    if kn < 128 {
        return None;
    }
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);

    for m_off in (0..=kn - 8).step_by(8) {
        let arr_ptr = u64::from_le_bytes(kbuf[m_off..m_off + 8].try_into().unwrap()) as usize;
        if arr_ptr < 0x1_0000 {
            continue;
        }
        let mut ptrs_buf = [0u8; 24];
        if read_bytes(arr_ptr, &mut ptrs_buf) != 24 {
            continue;
        }
        let mi0 = u64::from_le_bytes(ptrs_buf[0..8].try_into().unwrap()) as usize;
        let mi1 = u64::from_le_bytes(ptrs_buf[8..16].try_into().unwrap()) as usize;
        if mi0 < 0x1_0000 || mi1 < 0x1_0000 {
            continue;
        }
        let mut mi0_buf = [0u8; 80];
        let mut mi1_buf = [0u8; 80];
        if read_bytes(mi0, &mut mi0_buf) < 48 || read_bytes(mi1, &mut mi1_buf) < 48 {
            continue;
        }

        // Find (mi_fn_off, mi_name_off) shared by mi0 and mi1
        for fn_off in (0..=48).step_by(8) {
            let fn0 = u64::from_le_bytes(mi0_buf[fn_off..fn_off + 8].try_into().unwrap()) as usize;
            let fn1 = u64::from_le_bytes(mi1_buf[fn_off..fn_off + 8].try_into().unwrap()) as usize;
            let fn0_ok = fn0 >= il2cpp_base && fn0 < il2cpp_end;
            let fn1_ok = (fn1 >= il2cpp_base && fn1 < il2cpp_end) || fn1 == 0;
            if !fn0_ok || !fn1_ok {
                continue;
            }
            for name_off in (0..=56).step_by(8) {
                if name_off == fn_off {
                    continue;
                }
                let np0 =
                    u64::from_le_bytes(mi0_buf[name_off..name_off + 8].try_into().unwrap()) as usize;
                let np1 =
                    u64::from_le_bytes(mi1_buf[name_off..name_off + 8].try_into().unwrap()) as usize;
                if let (Some(_n0), Some(_n1)) = (
                    read_ascii_ident(np0, &read_bytes),
                    read_ascii_ident(np1, &read_bytes),
                ) {
                    // Find method_count u16 inside kbuf
                    let mut count_off = None;
                    for c_off in (m_off..kn.saturating_sub(2)).step_by(2) {
                        let cnt = u16::from_le_bytes(kbuf[c_off..c_off + 2].try_into().unwrap())
                            as usize;
                        if (2..=400).contains(&cnt) {
                            count_off = Some(c_off);
                            break;
                        }
                    }
                    let layout = Il2CppClassLayout {
                        methods_off: m_off,
                        method_count_off: count_off,
                        mi_fn_off: fn_off,
                        mi_name_off: name_off,
                    };
                    let methods = extract_class_methods(
                        klass_addr,
                        &layout,
                        il2cpp_base,
                        il2cpp_size,
                        &read_bytes,
                    );
                    if methods.len() >= 2 {
                        return Some((layout, methods));
                    }
                }
            }
        }
    }
    None
}

/// Extract `MethodInfo*` entries from `klass_addr` using a discovered [`Il2CppClassLayout`].
pub fn extract_class_methods<F>(
    klass_addr: usize,
    layout: &Il2CppClassLayout,
    il2cpp_base: usize,
    il2cpp_size: usize,
    read_bytes: &F,
) -> Vec<ClassMethodEntry>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    let mut kbuf = [0u8; 320];
    let kn = read_bytes(klass_addr, &mut kbuf);
    if kn < layout.methods_off + 8 {
        return Vec::new();
    }
    let arr_ptr = u64::from_le_bytes(
        kbuf[layout.methods_off..layout.methods_off + 8]
            .try_into()
            .unwrap(),
    ) as usize;
    if arr_ptr < 0x1_0000 {
        return Vec::new();
    }
    let max_cnt = layout
        .method_count_off
        .and_then(|off| {
            (off + 2 <= kn)
                .then(|| u16::from_le_bytes(kbuf[off..off + 2].try_into().unwrap()) as usize)
        })
        .filter(|&c| (1..=400).contains(&c))
        .unwrap_or(128);

    let mut arr_buf = vec![0u8; max_cnt * 8];
    let an = read_bytes(arr_ptr, &mut arr_buf);
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    let mut out = Vec::new();
    for i in 0..(an / 8) {
        let mi_addr = u64::from_le_bytes(arr_buf[i * 8..i * 8 + 8].try_into().unwrap()) as usize;
        if mi_addr < 0x1_0000 {
            break;
        }
        let mut mi_buf = [0u8; 80];
        let mn = read_bytes(mi_addr, &mut mi_buf);
        if mn < layout.mi_fn_off.max(layout.mi_name_off) + 8 {
            break;
        }
        let fn_ptr = u64::from_le_bytes(
            mi_buf[layout.mi_fn_off..layout.mi_fn_off + 8]
                .try_into()
                .unwrap(),
        ) as usize;
        let name_ptr = u64::from_le_bytes(
            mi_buf[layout.mi_name_off..layout.mi_name_off + 8]
                .try_into()
                .unwrap(),
        ) as usize;
        let Some(name) = read_ascii_ident(name_ptr, read_bytes) else {
            break;
        };
        if fn_ptr != 0 && (fn_ptr < il2cpp_base || fn_ptr >= il2cpp_end) {
            break;
        }
        out.push(ClassMethodEntry {
            method_info_addr: mi_addr,
            method_pointer: fn_ptr,
            name,
        });
    }
    out
}

/// Locate target symbol strings inside a metadata/binary buffer.
pub fn scan_metadata_target_strings(buf: &[u8], base_addr: usize) -> Vec<(&'static str, usize)> {
    const TARGETS: [(&str, &[u8]); 5] = [
        ("PlayerLoop", b"PlayerLoop"),
        ("FightProp", b"FightProp"),
        ("LifeState", b"LifeState"),
        ("BeingHit", b"BeingHit"),
        ("Fall", b"EvtAvatarFall"),
    ];
    let mut found = Vec::new();
    for (label, pat) in TARGETS {
        if let Some(idx) = buf.windows(pat.len()).position(|w| w == pat) {
            found.push((label, base_addr + idx));
        }
    }
    found
}

/// Method definition resolved from decrypted v24 metadata (`nameIndex` + `.NET` `0x06xxxxxx` token + `methodIndex`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMethodDef {
    pub name: String,
    pub name_index: u32,
    pub method_index: u32,
    pub token: u32,
    pub def_offset: usize,
}

/// Locate the metadata string table via `"<Module>\0"`, collect `nameIndex` values matching
/// `target_substrings`, and cross-reference `Il2CppMethodDefinition` entries (`0x06xxxxxx` token
/// + `methodIndex < max_method_count`) regardless of field shuffling.
pub fn scan_v24_method_definitions(
    meta: &[u8],
    target_substrings: &[&str],
    max_method_count: usize,
) -> (Option<usize>, Vec<ResolvedMethodDef>) {
    let Some(mod_off) = meta.windows(9).position(|w| w == b"<Module>\0") else {
        return (None, Vec::new());
    };
    // Standard IL2CPP string table starts either at `<Module>\0` or 1 byte earlier (`\0<Module>\0`)
    let str_base = if mod_off > 0 && meta[mod_off - 1] == 0 {
        mod_off - 1
    } else {
        mod_off
    };

    // Scan up to 24 MB of string table from `str_base` for matching method names, stopping at >=16 NUL padding
    let max_str_end = (str_base + 24 * 1024 * 1024).min(meta.len());
    let mut str_end = max_str_end;
    let mut name_map: Vec<(u32, String)> = Vec::new();
    let mut cur = str_base;
    let mut zero_run = 0usize;
    while cur < max_str_end {
        let Some(rel_nul) = meta[cur..max_str_end].iter().position(|&b| b == 0) else {
            break;
        };
        if rel_nul == 0 {
            zero_run += 1;
            if zero_run >= 16 && cur > str_base + 16 {
                str_end = cur;
                break;
            }
        } else {
            zero_run = 0;
            if (4..=96).contains(&rel_nul) {
                if let Ok(s) = core::str::from_utf8(&meta[cur..cur + rel_nul]) {
                    if target_substrings.iter().any(|pat| s.contains(pat)) && name_map.len() < 128 {
                        name_map.push(((cur - str_base) as u32, s.to_string()));
                    }
                }
            }
        }
        cur += rel_nul + 1;
    }
    if name_map.is_empty() {
        return (Some(str_base), Vec::new());
    }

    let mut resolved = Vec::new();
    // Scan metadata outside the string table for `u32 nameIndex` + `0x06xxxxxx` token + `methodIndex`
    for off in (0..=meta.len().saturating_sub(48)).step_by(4) {
        if off >= str_base && off < str_end {
            continue;
        }
        let val = u32::from_le_bytes(meta[off..off + 4].try_into().unwrap());
        let Some((_, name)) = name_map.iter().find(|(idx, _)| *idx == val) else {
            continue;
        };
        let win_start = off.saturating_sub(16);
        let win_end = (off + 40).min(meta.len().saturating_sub(4));
        let mut found_token = None;
        let mut found_idx = None;
        for w_off in (win_start..=win_end).step_by(4) {
            if w_off == off {
                continue;
            }
            let w = u32::from_le_bytes(meta[w_off..w_off + 4].try_into().unwrap());
            if found_token.is_none() && (w & 0xFF00_0000) == 0x0600_0000 && (w & 0x00FF_FFFF) > 0 {
                found_token = Some(w);
            } else if found_idx.is_none()
                && w > 0
                && (w as usize) < max_method_count
                && w != val
            {
                found_idx = Some(w);
            }
        }
        if let (Some(token), Some(method_index)) = (found_token, found_idx) {
            resolved.push(ResolvedMethodDef {
                name: name.clone(),
                name_index: val,
                method_index,
                token,
                def_offset: off,
            });
            if resolved.len() >= 32 {
                break;
            }
        }
    }
    (Some(str_base), resolved)
}

/// Resolve method definitions purely by relative `nameIndex` (`string_offset - str_base`)
/// and an adjacent `methodIndex` (`0 < idx < max_method_count`) within `±16 bytes`, without
/// requiring a standard `.NET` `0x06xxxxxx` token.
pub fn scan_v24_methods_by_name_index(
    meta: &[u8],
    str_base: usize,
    target_substrings: &[&str],
    max_method_count: usize,
) -> Vec<ResolvedMethodDef> {
    if str_base >= meta.len() || max_method_count == 0 {
        return Vec::new();
    }
    let str_end = (str_base + 32 * 1024 * 1024).min(meta.len());
    let mut name_map: Vec<(u32, String)> = Vec::new();
    let mut cur = str_base;
    while cur < str_end {
        let Some(rel_nul) = meta[cur..str_end].iter().position(|&b| b == 0) else {
            break;
        };
        if (4..=96).contains(&rel_nul) {
            if let Ok(s) = core::str::from_utf8(&meta[cur..cur + rel_nul]) {
                if target_substrings.iter().any(|pat| s.contains(pat)) {
                    name_map.push(((cur - str_base) as u32, s.to_string()));
                    if name_map.len() >= 128 {
                        break;
                    }
                }
            }
        }
        cur += rel_nul + 1;
    }
    if name_map.is_empty() {
        return Vec::new();
    }

    let mut resolved = Vec::new();
    for off in (0..=meta.len().saturating_sub(24)).step_by(4) {
        if off >= str_base && off < str_end {
            continue;
        }
        let val = u32::from_le_bytes(meta[off..off + 4].try_into().unwrap());
        let Some((_, name)) = name_map.iter().find(|(idx, _)| *idx == val) else {
            continue;
        };
        let win_start = off.saturating_sub(16);
        let win_end = (off + 16).min(meta.len().saturating_sub(4));
        for w_off in (win_start..=win_end).step_by(4) {
            if w_off == off {
                continue;
            }
            let w = u32::from_le_bytes(meta[w_off..w_off + 4].try_into().unwrap());
            if w > 0 && (w as usize) < max_method_count && w != val {
                resolved.push(ResolvedMethodDef {
                    name: name.clone(),
                    name_index: val,
                    method_index: w,
                    token: 0,
                    def_offset: off,
                });
                if resolved.len() >= 32 {
                    return resolved;
                }
                break;
            }
        }
    }
    resolved
}

/// Format the custom login-screen version banner replacing `OSRELWin7.2.0_R...`.
pub fn format_client_version_banner(patch: &str) -> String {
    format!(
        "Teyvat_Chronicle_Build{}_Patch{patch}",
        env!("CARGO_PKG_VERSION")
    )
}

/// Replace UTF-16LE `Il2CppString` occurrences starting with `needle_ascii` (e.g. `"OSRELWin7.2.0_R"`)
/// in `buf` with `banner` in UTF-16LE, zero-padding the remainder and updating the preceding 4-byte
/// `Il2CppString.length` field if it matches the original UTF-16 character count.
/// Returns the byte offsets in `buf` where replacements occurred.
pub fn patch_utf16le_il2cpp_string_in_slice(
    buf: &mut [u8],
    needle_ascii: &str,
    banner: &str,
) -> Vec<usize> {
    let needle_u16: Vec<u8> = needle_ascii
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let banner_u16: Vec<u16> = banner.encode_utf16().collect();
    if needle_u16.is_empty() || banner_u16.is_empty() || buf.len() < needle_u16.len() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut pos = 0usize;
    while pos + needle_u16.len() <= buf.len() {
        let Some(rel) = buf[pos..]
            .windows(needle_u16.len())
            .position(|w| w == needle_u16.as_slice())
        else {
            break;
        };
        let start = pos + rel;
        // Measure NUL-terminated UTF-16LE length up to 128 chars
        let mut char_len = 0usize;
        while start + char_len * 2 + 1 < buf.len() && char_len < 128 {
            let ch = u16::from_le_bytes([buf[start + char_len * 2], buf[start + char_len * 2 + 1]]);
            if ch == 0 {
                break;
            }
            char_len += 1;
        }
        if char_len >= banner_u16.len() {
            for (i, ch) in banner_u16.iter().enumerate() {
                let bytes = ch.to_le_bytes();
                buf[start + i * 2] = bytes[0];
                buf[start + i * 2 + 1] = bytes[1];
            }
            for i in banner_u16.len()..char_len {
                buf[start + i * 2] = 0;
                buf[start + i * 2 + 1] = 0;
            }
            if start >= 4 {
                let prev_len = i32::from_le_bytes(buf[start - 4..start].try_into().unwrap());
                if prev_len as usize == char_len {
                    buf[start - 4..start]
                        .copy_from_slice(&(banner_u16.len() as i32).to_le_bytes());
                }
            }
            hits.push(start);
        }
        pos = start + needle_u16.len();
    }
    hits
}

/// Live `MethodInfo` struct discovered in `.data` / `MEM_PRIVATE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveMethodInfoMatch {
    pub method_info_addr: usize,
    pub method_pointer: usize,
    pub invoker_pointer: usize,
    pub name: String,
}

/// Scan `data` for live `MethodInfo`-shaped structs (`[methodPointer in il2cpp, invoker in il2cpp, name_ptr -> C string]`)
/// whose method name contains any substring in `targets`.
pub fn scan_live_method_info_structs<F>(
    data: &[u8],
    data_base: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    targets: &[&str],
    read_bytes: F,
) -> Vec<LiveMethodInfoMatch>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    let mut matches = Vec::new();
    if data.len() < 24 || targets.is_empty() {
        return matches;
    }
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    for off in (0..=data.len() - 24).step_by(8) {
        let p_fn = u64::from_le_bytes(data[off..off + 8].try_into().unwrap()) as usize;
        if p_fn < il2cpp_base || p_fn >= il2cpp_end {
            continue;
        }
        let p_inv = u64::from_le_bytes(data[off + 8..off + 16].try_into().unwrap()) as usize;
        if p_inv < il2cpp_base || p_inv >= il2cpp_end {
            continue;
        }
        let p_name = u64::from_le_bytes(data[off + 16..off + 24].try_into().unwrap()) as usize;
        if p_name < 0x1_0000 {
            continue;
        }
        let mut sbuf = [0u8; 96];
        let sn = read_bytes(p_name, &mut sbuf);
        if sn < 4 {
            continue;
        }
        let Some(nul) = sbuf[..sn].iter().position(|&b| b == 0) else {
            continue;
        };
        if !(4..=80).contains(&nul) || !sbuf[..nul].iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            continue;
        }
        if let Ok(name) = core::str::from_utf8(&sbuf[..nul]) {
            if targets.iter().any(|t| name.contains(t)) {
                matches.push(LiveMethodInfoMatch {
                    method_info_addr: data_base + off,
                    method_pointer: p_fn,
                    invoker_pointer: p_inv,
                    name: name.to_string(),
                });
                if matches.len() >= 32 {
                    break;
                }
            }
        }
    }
    matches
}


/// Discovered `Il2CppCodeGenModule` entry inside a `codeGenModules` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredCodeGenModule {
    pub module_struct_addr: usize,
    pub module_name: String,
    pub name_offset: usize,
    pub method_pointers_count: usize,
    pub method_pointers_addr: usize,
    pub sample_ptrs: [usize; 4],
}

/// Discovered `Il2CppCodeRegistration::codeGenModules` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeGenModuleTableMatch {
    pub reg_field_addr: usize,
    pub modules_count: usize,
    pub modules_array_addr: usize,
    pub modules: Vec<DiscoveredCodeGenModule>,
}

fn read_ascii_dll_name<F>(addr: usize, read_bytes: &F) -> Option<String>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    if addr < 0x1_0000 {
        return None;
    }
    let mut buf = [0u8; 96];
    let n = read_bytes(addr, &mut buf);
    if n < 5 {
        return None;
    }
    let nul = buf[..n].iter().position(|&b| b == 0)?;
    if !(5..=80).contains(&nul) {
        return None;
    }
    let bytes = &buf[..nul];
    if !bytes.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
        return None;
    }
    let s = core::str::from_utf8(bytes).ok()?;
    if s.ends_with(".dll") || s.ends_with(".exe") {
        Some(s.to_string())
    } else {
        None
    }
}

/// Scan `data` (`data_base`) for `(codeGenModulesCount: 30..=500, codeGenModules: *const *const Il2CppCodeGenModule)`
/// without assuming where the `.dll` strings live or the exact field order inside `Il2CppCodeGenModule`.
pub fn scan_codegen_modules_table<F>(
    data: &[u8],
    data_base: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    read_bytes: F,
) -> Vec<CodeGenModuleTableMatch>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    let mut results = Vec::new();
    if data.len() < 16 {
        return results;
    }
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    for off in (0..=data.len() - 16).step_by(8) {
        let count = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        if !(30..=500).contains(&count) {
            continue;
        }
        let arr_addr = u64::from_le_bytes(data[off + 8..off + 16].try_into().unwrap()) as usize;
        if arr_addr < 0x1_0000 {
            continue;
        }
        let mut ptrs_buf = [0u8; 24];
        if read_bytes(arr_addr, &mut ptrs_buf) != 24 {
            continue;
        }
        let m0 = u64::from_le_bytes(ptrs_buf[0..8].try_into().unwrap()) as usize;
        let m1 = u64::from_le_bytes(ptrs_buf[8..16].try_into().unwrap()) as usize;
        let m2 = u64::from_le_bytes(ptrs_buf[16..24].try_into().unwrap()) as usize;
        if m0 < 0x1_0000 || m1 < 0x1_0000 || m2 < 0x1_0000 {
            continue;
        }
        let mut dll_probe_hits = 0u32;
        for m_probe in [m0, m1, m2] {
            let mut m_bytes = [0u8; 72];
            let mn = read_bytes(m_probe, &mut m_bytes);
            if mn < 16 {
                continue;
            }
            let max_slot = (mn - 8).min(64);
            for slot in (0..=max_slot).step_by(8) {
                let name_ptr =
                    u64::from_le_bytes(m_bytes[slot..slot + 8].try_into().unwrap()) as usize;
                if read_ascii_dll_name(name_ptr, &read_bytes).is_some() {
                    dll_probe_hits += 1;
                    break;
                }
            }
        }
        if dll_probe_hits < 2 {
            continue;
        }

        // Walk all `count` Il2CppCodeGenModule pointers
        let mut raw_arr = vec![0u8; count * 8];
        if read_bytes(arr_addr, &mut raw_arr) < count * 8 {
            continue;
        }
        let mut modules = Vec::new();
        for i in 0..count {
            let m_addr = u64::from_le_bytes(raw_arr[i * 8..i * 8 + 8].try_into().unwrap()) as usize;
            let mut m_bytes = [0u8; 96];
            let mn = read_bytes(m_addr, &mut m_bytes);
            if mn < 16 {
                continue;
            }
            let mut found_name = None;
            let max_slot = (mn - 8).min(64);
            for slot in (0..=max_slot).step_by(8) {
                let name_ptr =
                    u64::from_le_bytes(m_bytes[slot..slot + 8].try_into().unwrap()) as usize;
                if let Some(s) = read_ascii_dll_name(name_ptr, &read_bytes) {
                    found_name = Some((slot, s));
                    break;
                }
            }
            let Some((name_off, module_name)) = found_name else {
                continue;
            };
            // Inspect `m_bytes` for (methodPointerCount: u32, methodPointers: *const usize)
            let mut found_cnt = 0usize;
            let mut found_ptrs = 0usize;
            let mut sample = [0usize; 4];
            'inner: for c_off in (0..=mn.saturating_sub(4)).step_by(4) {
                let c = u32::from_le_bytes(m_bytes[c_off..c_off + 4].try_into().unwrap()) as usize;
                if !(10..=1_000_000).contains(&c) {
                    continue;
                }
                for p_off in (0..=mn.saturating_sub(8)).step_by(8) {
                    if p_off == name_off {
                        continue;
                    }
                    let p_arr =
                        u64::from_le_bytes(m_bytes[p_off..p_off + 8].try_into().unwrap()) as usize;
                    if p_arr < 0x1_0000 {
                        continue;
                    }
                    let mut quad_buf = [0u8; 32];
                    if read_bytes(p_arr, &mut quad_buf) == 32 {
                        let q0 = u64::from_le_bytes(quad_buf[0..8].try_into().unwrap()) as usize;
                        let q1 = u64::from_le_bytes(quad_buf[8..16].try_into().unwrap()) as usize;
                        if q0 >= il2cpp_base
                            && q0 < il2cpp_end
                            && q1 >= il2cpp_base
                            && q1 < il2cpp_end
                        {
                            found_cnt = c;
                            found_ptrs = p_arr;
                            sample = [
                                q0,
                                q1,
                                u64::from_le_bytes(quad_buf[16..24].try_into().unwrap()) as usize,
                                u64::from_le_bytes(quad_buf[24..32].try_into().unwrap()) as usize,
                            ];
                            break 'inner;
                        }
                    }
                }
            }
            modules.push(DiscoveredCodeGenModule {
                module_struct_addr: m_addr,
                module_name,
                name_offset: name_off,
                method_pointers_count: found_cnt,
                method_pointers_addr: found_ptrs,
                sample_ptrs: sample,
            });
        }
        if modules.len() < 10 {
            continue;
        }
        results.push(CodeGenModuleTableMatch {
            reg_field_addr: data_base + off,
            modules_count: count,
            modules_array_addr: arr_addr,
            modules,
        });
        if results.len() >= 4 {
            break;
        }
    }
    results
}

/// Scan `.rdata` / `.data` for an `Il2CppCodeGenModule` whose `moduleName` points to
/// `module_name` (e.g. `b"Assembly-CSharp.dll\0"`), extracting `(methodPointerCount, methodPointers)`.
pub fn scan_codegen_module_by_name(
    data: &[u8],
    data_base: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    module_name: &[u8],
) -> Vec<CodeRegistrationMatch> {
    let mut matches = Vec::new();
    if data.len() < 32 || module_name.is_empty() {
        return matches;
    }
    let il2cpp_end = il2cpp_base.saturating_add(il2cpp_size);
    let data_end = data_base.saturating_add(data.len());
    let mut name_vas = Vec::new();
    for (i, w) in data.windows(module_name.len()).enumerate() {
        if w == module_name {
            name_vas.push((data_base + i) as u64);
        }
    }
    if name_vas.is_empty() {
        return matches;
    }
    for off in (0..=data.len() - 24).step_by(8) {
        let ptr_name = u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
        if !name_vas.contains(&ptr_name) {
            continue;
        }
        // Standard Il2CppCodeGenModule: +0 moduleName, +8 methodPointerCount (u32), +16 methodPointers
        let count = u32::from_le_bytes(data[off + 8..off + 12].try_into().unwrap()) as usize;
        let ptrs = u64::from_le_bytes(data[off + 16..off + 24].try_into().unwrap()) as usize;
        if (1_000..=1_000_000).contains(&count) {
            let ptrs_ok = if ptrs >= data_base
                && ptrs.checked_add(16).is_some_and(|end| end <= data_end)
            {
                let rel = ptrs - data_base;
                let p0 = u64::from_le_bytes(data[rel..rel + 8].try_into().unwrap()) as usize;
                let p1 = u64::from_le_bytes(data[rel + 8..rel + 16].try_into().unwrap()) as usize;
                (p0 >= il2cpp_base && p0 < il2cpp_end) && (p1 >= il2cpp_base && p1 < il2cpp_end)
            } else {
                ptrs >= il2cpp_base && ptrs < il2cpp_end
            };
            if ptrs_ok {
                matches.push(CodeRegistrationMatch {
                    struct_addr: data_base + off,
                    method_pointers_count: count,
                    method_pointers_addr: ptrs,
                });
            }
        }
    }
    matches
}


/// Parse an in-memory PE image header starting at `module_base` (read-only).
///
/// # Safety
/// `module_base` must point to a valid mapped PE image in the current process.
pub unsafe fn inspect_pe_sections(module_base: usize) -> Vec<PeSectionInfo> {
    if module_base == 0 {
        return Vec::new();
    }
    let dos = module_base as *const u8;
    if *dos != b'M' || *dos.add(1) != b'Z' {
        return Vec::new();
    }
    let e_lfanew = *(dos.add(0x3C) as *const u32) as usize;
    let nt = dos.add(e_lfanew);
    if *nt != b'P' || *nt.add(1) != b'E' {
        return Vec::new();
    }
    let file_hdr = nt.add(4);
    let num_sections = *(file_hdr.add(2) as *const u16) as usize;
    let opt_hdr_size = *(file_hdr.add(16) as *const u16) as usize;
    let sec_base = file_hdr.add(20 + opt_hdr_size);

    let mut sections = Vec::with_capacity(num_sections);
    for idx in 0..num_sections {
        let sec = sec_base.add(idx * 40);
        let raw_name = std::slice::from_raw_parts(sec, 8);
        let end = raw_name.iter().position(|&b| b == 0).unwrap_or(8);
        let name = String::from_utf8_lossy(&raw_name[..end]).into_owned();
        let virtual_size = *(sec.add(8) as *const u32) as usize;
        let virtual_addr = *(sec.add(12) as *const u32) as usize;
        let chars = *(sec.add(36) as *const u32);
        let executable = (chars & 0x2000_0000) != 0; // IMAGE_SCN_MEM_EXECUTE
        sections.push(PeSectionInfo {
            name,
            base: module_base + virtual_addr,
            size: virtual_size,
            executable,
        });
    }
    sections
}

/// Masked AOB pattern scan over a byte slice (`None` = wildcard `??`).
pub fn scan_pattern(haystack: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    if pattern.is_empty() || haystack.len() < pattern.len() {
        return None;
    }
    'outer: for i in 0..=haystack.len() - pattern.len() {
        for (j, pat) in pattern.iter().enumerate() {
            if let Some(expected) = pat {
                if haystack[i + j] != *expected {
                    continue 'outer;
                }
            }
        }
        return Some(i);
    }
    None
}

#[cfg(target_os = "windows")]
pub mod win32 {
    use super::*;
    use core::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    pub struct MemoryBasicInformation {
        pub base_address: *mut c_void,
        pub allocation_base: *mut c_void,
        pub allocation_protect: u32,
        pub partition_id: u16,
        pub region_size: usize,
        pub state: u32,
        pub protect: u32,
        pub mem_type: u32,
    }

    extern "system" {
        pub fn GetModuleHandleA(lp_module_name: *const u8) -> usize;
        pub fn GetCurrentProcess() -> isize;
        pub fn ReadProcessMemory(
            h_process: isize,
            lp_base_address: *const c_void,
            lp_buffer: *mut c_void,
            n_size: usize,
            lp_number_of_bytes_read: *mut usize,
        ) -> i32;
        pub fn VirtualQuery(
            lp_address: *const c_void,
            lp_buffer: *mut MemoryBasicInformation,
            dw_length: usize,
        ) -> usize;
    }

    const MEM_COMMIT: u32 = 0x1000;
    const MEM_MAPPED: u32 = 0x40000;
    const MEM_PRIVATE: u32 = 0x20000;
    const PAGE_READONLY: u32 = 0x02;
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_EXECUTE_READ: u32 = 0x20;
    const PAGE_EXECUTE_READWRITE: u32 = 0x40;

    /// Safely read memory from the current process without risking `STATUS_ACCESS_VIOLATION`.
    pub fn safe_read_memory(addr: usize, out: &mut [u8]) -> usize {
        let mut bytes_read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                GetCurrentProcess(),
                addr as *const c_void,
                out.as_mut_ptr() as *mut c_void,
                out.len(),
                &mut bytes_read,
            )
        };
        if ok == 0 {
            0
        } else {
            bytes_read
        }
    }

    /// Read a large PE section or RAM region in 8 MB chunks via `safe_read_memory`.
    pub fn safe_read_region_chunked(addr: usize, total_size: usize) -> Vec<u8> {
        let mut out = vec![0u8; total_size];
        let mut off = 0usize;
        const CHUNK: usize = 8 * 1024 * 1024;
        while off < total_size {
            let to_read = (total_size - off).min(CHUNK);
            let n = safe_read_memory(addr + off, &mut out[off..off + to_read]);
            if n == 0 {
                break;
            }
            off += n;
        }
        out.truncate(off);
        out
    }

    /// Safely read 4 consecutive 64-bit pointers from `addr` via `ReadProcessMemory`.
    pub fn safe_read_ptr_quad(addr: usize) -> Option<[usize; 4]> {
        let mut buf = [0u8; 32];
        if safe_read_memory(addr, &mut buf) != 32 {
            return None;
        }
        Some([
            usize::from_le_bytes(buf[0..8].try_into().unwrap()),
            usize::from_le_bytes(buf[8..16].try_into().unwrap()),
            usize::from_le_bytes(buf[16..24].try_into().unwrap()),
            usize::from_le_bytes(buf[24..32].try_into().unwrap()),
        ])
    }

    /// Locate the main `GenshinImpact.exe` module base and its `.text` / `il2cpp` sections.
    pub fn discover_main_sections() -> (usize, Vec<PeSectionInfo>) {
        unsafe {
            let base = GetModuleHandleA(core::ptr::null());
            if base == 0 {
                return (0, Vec::new());
            }
            (base, inspect_pe_sections(base))
        }
    }

    /// Scan committed `MEM_PRIVATE` and `MEM_MAPPED` regions (`>= 16 MB`) with readable
    /// protections (`PAGE_READONLY | PAGE_READWRITE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE`)
    /// for decrypted IL2CPP metadata (`0xFAB11BAF` or structural IL2CPP strings), using
    /// `ReadProcessMemory` so concurrent unmaps never crash the process.
    pub fn find_decrypted_metadata_in_ram() -> Option<(usize, usize, MetadataMatchKind)> {
        let mut addr = 0usize;
        let mut mbi = MemoryBasicInformation::default();
        let magic_bytes = IL2CPP_METADATA_MAGIC.to_le_bytes();
        let readable_mask =
            PAGE_READONLY | PAGE_READWRITE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE;
        let mut chunk = vec![0u8; 4 * 1024 * 1024];
        unsafe {
            while VirtualQuery(
                addr as *const c_void,
                &mut mbi,
                core::mem::size_of::<MemoryBasicInformation>(),
            ) != 0
            {
                let next = (mbi.base_address as usize).saturating_add(mbi.region_size);
                if next <= addr {
                    break;
                }
                addr = next;
                if mbi.state == MEM_COMMIT
                    && (mbi.mem_type == MEM_PRIVATE || mbi.mem_type == MEM_MAPPED)
                    && (mbi.protect & readable_mask) != 0
                    && (mbi.protect & 0x100) == 0 // exclude PAGE_GUARD
                    && mbi.region_size >= 16 * 1024 * 1024
                {
                    let base = mbi.base_address as usize;
                    let mut head = [0u8; 32];
                    if safe_read_memory(base, &mut head) == 32
                        && head[..4] == magic_bytes
                        && Il2CppMetadataHeader::from_bytes(&head).is_some()
                    {
                        return Some((base, mbi.region_size, MetadataMatchKind::MagicHeader));
                    }
                    let scan_len = mbi.region_size.min(96 * 1024 * 1024);
                    let mut off = 0usize;
                    let mut hits_mask = 0u8;
                    while off < scan_len {
                        let to_read = (scan_len - off).min(chunk.len());
                        let n = safe_read_memory(base + off, &mut chunk[..to_read]);
                        if n == 0 {
                            break;
                        }
                        let slice = &chunk[..n];
                        for pos in (0..n.saturating_sub(32)).step_by(4) {
                            if slice[pos..pos + 4] == magic_bytes
                                && Il2CppMetadataHeader::from_bytes(&slice[pos..pos + 32]).is_some()
                            {
                                let found = base + off + pos;
                                return Some((
                                    found,
                                    mbi.region_size.saturating_sub(off + pos),
                                    MetadataMatchKind::MagicHeader,
                                ));
                            }
                        }
                        if (hits_mask & 1) == 0
                            && slice.windows(19).any(|w| w == b"Assembly-CSharp.dll")
                        {
                            hits_mask |= 1;
                        }
                        if (hits_mask & 2) == 0
                            && slice.windows(26).any(|w| w == b"UnityEngine.CoreModule.dll")
                        {
                            hits_mask |= 2;
                        }
                        if (hits_mask & 4) == 0 && slice.windows(8).any(|w| w == b"MoleMole") {
                            hits_mask |= 4;
                        }
                        if mbi.region_size >= 40 * 1024 * 1024 && hits_mask.count_ones() >= 2 {
                            return Some((
                                base,
                                mbi.region_size,
                                MetadataMatchKind::StructuralStrings,
                            ));
                        }
                        if off + n >= scan_len {
                            break;
                        }
                        off += n.saturating_sub(64);
                    }
                }
            }
        }
        None
    }

    /// Scan `MEM_PRIVATE` heap regions (`64 KB ..= 32 MB`, `PAGE_READWRITE | PAGE_READONLY`)
    /// for dynamically allocated `codeGenModules` tables or `CustomCodeGenModule` structs.
    pub fn scan_private_heap_codegen_modules(
        il2cpp_base: usize,
        il2cpp_size: usize,
        name_vas: &[u64],
    ) -> (Vec<CodeGenModuleTableMatch>, Vec<CustomCodeGenModuleMatch>) {
        let mut tables = Vec::new();
        let mut custom = Vec::new();
        let mut addr = 0usize;
        let mut mbi = MemoryBasicInformation::default();
        let rw_ro = PAGE_READONLY | PAGE_READWRITE;
        unsafe {
            while VirtualQuery(
                addr as *const c_void,
                &mut mbi,
                core::mem::size_of::<MemoryBasicInformation>(),
            ) != 0
            {
                let next = (mbi.base_address as usize).saturating_add(mbi.region_size);
                if next <= addr {
                    break;
                }
                addr = next;
                if mbi.state == MEM_COMMIT
                    && mbi.mem_type == MEM_PRIVATE
                    && (mbi.protect & rw_ro) != 0
                    && (mbi.protect & 0x100) == 0
                    && mbi.region_size >= 64 * 1024
                    && mbi.region_size <= 32 * 1024 * 1024
                {
                    let base = mbi.base_address as usize;
                    let buf = safe_read_region_chunked(base, mbi.region_size);
                    if !buf.is_empty() {
                        if tables.len() < 4 {
                            tables.extend(scan_codegen_modules_table(
                                &buf,
                                base,
                                il2cpp_base,
                                il2cpp_size,
                                safe_read_memory,
                            ));
                        }
                        if custom.len() < 8 && !name_vas.is_empty() {
                            custom.extend(scan_codegen_module_window(
                                &buf,
                                base,
                                name_vas,
                                il2cpp_base,
                                il2cpp_size,
                                safe_read_ptr_quad,
                            ));
                        }
                        if tables.len() >= 4 && custom.len() >= 8 {
                            break;
                        }
                    }
                }
            }
        }
        (tables, custom)
    }

    /// Replace runtime display occurrences of `OSRELWin7.2.0_R...` in `.rdata` (ASCII & UTF-16LE)
    /// with `banner` (`Teyvat_Chronicle_Build..._Patch7.2.0`) without touching disk files or
    /// short `OSRELWin7.2.0` dispatch keys.
    pub fn patch_osrelwin_banner_in_memory(
        rdata: &[u8],
        rdata_base: usize,
        banner: &str,
    ) -> Vec<usize> {
        const PAGE_READWRITE: u32 = 0x04;
        extern "system" {
            fn VirtualProtect(
                lp_address: *mut c_void,
                dw_size: usize,
                fl_new_protect: u32,
                lpfl_old_protect: *mut u32,
            ) -> i32;
        }
        let mut patched = Vec::new();
        let needle_ascii = b"OSRELWin7.2.0_R";
        let mut pos = 0usize;
        while let Some(rel) = rdata[pos..].windows(needle_ascii.len()).position(|w| w == needle_ascii) {
            let start = pos + rel;
            if let Some(nul) = rdata[start..].iter().take(96).position(|&b| b == 0) {
                if nul >= banner.len() {
                    let target = rdata_base + start;
                    let mut old_prot = 0u32;
                    unsafe {
                        if VirtualProtect(target as *mut c_void, nul + 1, PAGE_READWRITE, &mut old_prot) != 0 {
                            let dst = core::slice::from_raw_parts_mut(target as *mut u8, nul + 1);
                            dst.fill(0);
                            dst[..banner.len()].copy_from_slice(banner.as_bytes());
                            let mut dummy = 0u32;
                            let _ = VirtualProtect(target as *mut c_void, nul + 1, old_prot, &mut dummy);
                            patched.push(target);
                        }
                    }
                }
            }
            pos = start + needle_ascii.len();
        }
        patched
    }

    /// Scan `MEM_PRIVATE` `PAGE_READWRITE` heap pages (`4 KB..=64 MB`) for UTF-16LE
    /// `Il2CppString` instances starting with `"OSRELWin7.2.0_R"` and patch them in-place
    /// with `banner` (`Teyvat_Chronicle_Build..._Patch7.2.0`).
    pub fn patch_osrelwin_utf16_in_heap(banner: &str) -> Vec<usize> {
        extern "system" {
            fn WriteProcessMemory(
                h_process: isize,
                lp_base_address: *mut c_void,
                lp_buffer: *const c_void,
                n_size: usize,
                lp_number_of_bytes_written: *mut usize,
            ) -> i32;
        }
        let mut patched_addrs = Vec::new();
        let mut addr = 0usize;
        let mut mbi = MemoryBasicInformation::default();
        unsafe {
            while VirtualQuery(
                addr as *const c_void,
                &mut mbi,
                core::mem::size_of::<MemoryBasicInformation>(),
            ) != 0
            {
                let next = (mbi.base_address as usize).saturating_add(mbi.region_size);
                if next <= addr {
                    break;
                }
                addr = next;
                if mbi.state == MEM_COMMIT
                    && mbi.mem_type == MEM_PRIVATE
                    && (mbi.protect & PAGE_READWRITE) != 0
                    && (mbi.protect & 0x100) == 0
                    && mbi.region_size >= 4096
                    && mbi.region_size <= 64 * 1024 * 1024
                {
                    let base = mbi.base_address as usize;
                    let mut buf = safe_read_region_chunked(base, mbi.region_size);
                    if buf.is_empty() {
                        continue;
                    }
                    let hits = patch_utf16le_il2cpp_string_in_slice(
                        &mut buf,
                        "OSRELWin7.2.0_R",
                        banner,
                    );
                    for start in hits {
                        let write_off = start.saturating_sub(4);
                        let write_len = (buf.len() - write_off).min(100);
                        let mut written = 0usize;
                        let ok = WriteProcessMemory(
                            GetCurrentProcess(),
                            (base + write_off) as *mut c_void,
                            buf[write_off..].as_ptr() as *const c_void,
                            write_len,
                            &mut written,
                        );
                        if ok != 0 {
                            patched_addrs.push(base + start);
                        }
                    }
                }
            }
        }
        patched_addrs
    }

    /// Resolved IL2CPP C API exports if exposed by the host module (`GameAssembly` / `UserAssembly` / main exe).
    pub struct Il2CppRuntimeApi {
        pub domain_get: extern "C" fn() -> *const c_void,
        pub domain_get_assemblies:
            extern "C" fn(*const c_void, *mut usize) -> *const *const c_void,
        pub assembly_get_image: extern "C" fn(*const c_void) -> *const c_void,
        pub class_from_name:
            extern "C" fn(*const c_void, *const u8, *const u8) -> *const c_void,
        pub class_get_method_from_name:
            extern "C" fn(*const c_void, *const u8, i32) -> *const c_void,
    }

    impl Il2CppRuntimeApi {
        /// Attempt to resolve `il2cpp_*` exports via `GetProcAddress` across loaded Unity modules.
        pub fn try_resolve() -> Option<Self> {
            extern "system" {
                fn GetProcAddress(h_module: usize, lp_proc_name: *const u8) -> usize;
            }
            let candidates = [
                unsafe { GetModuleHandleA(core::ptr::null()) },
                unsafe { GetModuleHandleA(b"UserAssembly.dll\0".as_ptr()) },
                unsafe { GetModuleHandleA(b"GameAssembly.dll\0".as_ptr()) },
            ];
            for hmod in candidates {
                if hmod == 0 {
                    continue;
                }
                let p_dom = unsafe { GetProcAddress(hmod, b"il2cpp_domain_get\0".as_ptr()) };
                let p_asms =
                    unsafe { GetProcAddress(hmod, b"il2cpp_domain_get_assemblies\0".as_ptr()) };
                let p_img =
                    unsafe { GetProcAddress(hmod, b"il2cpp_assembly_get_image\0".as_ptr()) };
                let p_cls = unsafe { GetProcAddress(hmod, b"il2cpp_class_from_name\0".as_ptr()) };
                let p_mth = unsafe {
                    GetProcAddress(hmod, b"il2cpp_class_get_method_from_name\0".as_ptr())
                };
                if p_dom != 0 && p_asms != 0 && p_img != 0 && p_cls != 0 && p_mth != 0 {
                    return Some(unsafe {
                        Self {
                            domain_get: core::mem::transmute(p_dom),
                            domain_get_assemblies: core::mem::transmute(p_asms),
                            assembly_get_image: core::mem::transmute(p_img),
                            class_from_name: core::mem::transmute(p_cls),
                            class_get_method_from_name: core::mem::transmute(p_mth),
                        }
                    });
                }
            }
            None
        }

        /// Resolve `(MethodInfo*, methodPointer)` by `(namespace, class_name, method_name, arg_count)`.
        pub fn resolve_method(
            &self,
            ns: &str,
            class_name: &str,
            method_name: &str,
            arg_count: i32,
        ) -> Option<(usize, usize)> {
            let dom = (self.domain_get)();
            if dom.is_null() {
                return None;
            }
            let mut count = 0usize;
            let asms = (self.domain_get_assemblies)(dom, &mut count);
            if asms.is_null() || count == 0 {
                return None;
            }
            let mut ns_c = ns.as_bytes().to_vec();
            ns_c.push(0);
            let mut cls_c = class_name.as_bytes().to_vec();
            cls_c.push(0);
            let mut mth_c = method_name.as_bytes().to_vec();
            mth_c.push(0);

            for i in 0..count {
                let asm = unsafe { *asms.add(i) };
                if asm.is_null() {
                    continue;
                }
                let img = (self.assembly_get_image)(asm);
                if img.is_null() {
                    continue;
                }
                let klass = (self.class_from_name)(img, ns_c.as_ptr(), cls_c.as_ptr());
                if klass.is_null() {
                    continue;
                }
                let minfo = (self.class_get_method_from_name)(klass, mth_c.as_ptr(), arg_count);
                if !minfo.is_null() {
                    let fn_ptr = unsafe { *(minfo as *const usize) };
                    return Some((minfo as usize, fn_ptr));
                }
            }
            None
        }
    }

    /// Scan `MEM_PRIVATE` (`PAGE_READWRITE`) heap regions (`64 KB..=32 MB`) for live `MethodInfo` structs.
    pub fn scan_private_heap_method_infos(
        il2cpp_base: usize,
        il2cpp_size: usize,
        targets: &[&str],
    ) -> Vec<LiveMethodInfoMatch> {
        let mut all = Vec::new();
        let mut addr = 0usize;
        let mut mbi = MemoryBasicInformation::default();
        unsafe {
            while VirtualQuery(
                addr as *const c_void,
                &mut mbi,
                core::mem::size_of::<MemoryBasicInformation>(),
            ) != 0
            {
                let next = (mbi.base_address as usize).saturating_add(mbi.region_size);
                if next <= addr {
                    break;
                }
                addr = next;
                if mbi.state == MEM_COMMIT
                    && mbi.mem_type == MEM_PRIVATE
                    && (mbi.protect & PAGE_READWRITE) != 0
                    && (mbi.protect & 0x100) == 0
                    && mbi.region_size >= 64 * 1024
                    && mbi.region_size <= 32 * 1024 * 1024
                {
                    let base = mbi.base_address as usize;
                    let buf = safe_read_region_chunked(base, mbi.region_size);
                    if !buf.is_empty() {
                        all.extend(scan_live_method_info_structs(
                            &buf,
                            base,
                            il2cpp_base,
                            il2cpp_size,
                            targets,
                            safe_read_memory,
                        ));
                        if all.len() >= 32 {
                            break;
                        }
                    }
                }
            }
        }
        all
    }
}

/// MethodInfo entry decoded using Genshin 7.2.0's 56-byte (`0x38`) layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V72MethodEntry {
    pub method_info_addr: usize,
    pub method_pointer: usize,
    pub invoker_pointer: usize,
    pub method_index: u32,
    pub q28: u64,
    pub params_count: u8,
}

/// Il2CppClass hit decoded via Genshin 7.2.0's structural signature (`+0x30 == +0x98`, `+0x88 -> name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V72Il2CppClassHit {
    pub klass_addr: usize,
    pub name: String,
    pub methods: Vec<V72MethodEntry>,
}

/// Extract `MethodInfo*` entries from an `Il2CppClass*` using the 7.2.0 layout (`+0x30` methods array).
pub fn extract_v72_class_methods<F>(
    kp: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    read_mem: F,
) -> Vec<V72MethodEntry>
where
    F: Fn(usize, &mut [u8]) -> usize,
{
    let mut out = Vec::new();
    let mut hdr = [0u8; 0x40];
    if read_mem(kp, &mut hdr) < 0x38 {
        return out;
    }
    let methods_arr = u64::from_le_bytes(hdr[0x30..0x38].try_into().unwrap()) as usize;
    if methods_arr < 0x1_0000 {
        return out;
    }
    let mut ptrs = [0u8; 64 * 8];
    let n = read_mem(methods_arr, &mut ptrs);
    for i in 0..(n / 8) {
        let mi = u64::from_le_bytes(ptrs[i * 8..i * 8 + 8].try_into().unwrap()) as usize;
        if mi < 0x1_0000 {
            break;
        }
        let mut mbuf = [0u8; 0x38];
        if read_mem(mi, &mut mbuf) < 0x30 {
            break;
        }
        let fn_ptr = u64::from_le_bytes(mbuf[0x00..0x08].try_into().unwrap()) as usize;
        let inv_ptr = u64::from_le_bytes(mbuf[0x18..0x20].try_into().unwrap()) as usize;
        let idx = u32::from_le_bytes(mbuf[0x20..0x24].try_into().unwrap());
        let q28 = u64::from_le_bytes(mbuf[0x28..0x30].try_into().unwrap());
        if !(il2cpp_base..il2cpp_base + il2cpp_size).contains(&fn_ptr) && inv_ptr == 0 {
            break;
        }
        let params_count = ((q28 >> 48) & 0xff) as u8;
        out.push(V72MethodEntry {
            method_info_addr: mi,
            method_pointer: fn_ptr,
            invoker_pointer: inv_ptr,
            method_index: idx,
            q28,
            params_count,
        });
    }
    out
}

/// Scan a decrypted IL2CPP metadata/heap buffer for `Il2CppClass` structs matching `keywords`
/// using the 7.2.0 structural signature (`+0x30 == +0x98`, `+0x88 -> ASCII name`).
pub fn scan_v72_il2cpp_classes_in_meta<F>(
    buf: &[u8],
    meta_base: usize,
    il2cpp_base: usize,
    il2cpp_size: usize,
    keywords: &[&str],
    max_hits: usize,
    read_mem: F,
) -> Vec<V72Il2CppClassHit>
where
    F: Fn(usize, &mut [u8]) -> usize + Copy,
{
    let meta_end = meta_base + buf.len();
    let mut runtime_hits = Vec::new();
    let mut data_hits = Vec::new();

    for off in (0..buf.len().saturating_sub(0x108)).step_by(8) {
        let klass_va = meta_base + off;
        let name_ptr = u64::from_le_bytes(buf[off + 0x88..off + 0x90].try_into().unwrap()) as usize;
        if !(meta_base..meta_end).contains(&name_ptr) {
            continue;
        }
        let m30 = u64::from_le_bytes(buf[off + 0x30..off + 0x38].try_into().unwrap()) as usize;
        let m98 = u64::from_le_bytes(buf[off + 0x98..off + 0xa0].try_into().unwrap()) as usize;
        if m30 != m98 || !(meta_base..meta_end).contains(&m30) {
            continue;
        }
        let name_off = name_ptr - meta_base;
        let raw_name = &buf[name_off..(name_off + 64).min(buf.len())];
        let Some(nul) = raw_name.iter().position(|&b| b == 0) else {
            continue;
        };
        if nul < 3 || !raw_name[..nul].iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            continue;
        }
        let Ok(cname) = core::str::from_utf8(&raw_name[..nul]) else {
            continue;
        };
        if !keywords.iter().any(|kw| cname.contains(kw)) {
            continue;
        }
        let methods = extract_v72_class_methods(klass_va, il2cpp_base, il2cpp_size, read_mem);
        if methods.is_empty() {
            continue;
        }
        let is_data_only = cname.ends_with("AssetData")
            || cname.ends_with("Config")
            || cname.ends_with("Excel");
        let hit = V72Il2CppClassHit {
            klass_addr: klass_va,
            name: cname.to_string(),
            methods,
        };
        if is_data_only {
            if data_hits.len() < 8 {
                data_hits.push(hit);
            }
        } else {
            runtime_hits.push(hit);
            if runtime_hits.len() >= max_hits {
                break;
            }
        }
    }

    if runtime_hits.len() < max_hits {
        let rem = max_hits - runtime_hits.len();
        runtime_hits.extend(data_hits.into_iter().take(rem));
    }
    runtime_hits
}

/// Serialize discovered 7.2.0 `Il2CppClass` & `MethodInfo` entries to a JSON manifest.
pub fn format_v72_manifest_json(hits: &[V72Il2CppClassHit]) -> String {
    let mut out = String::with_capacity(hits.len() * 256 + 64);
    out.push_str("{\n  \"version\": \"7.2.0\",\n  \"class_count\": ");
    out.push_str(&hits.len().to_string());
    out.push_str(",\n  \"classes\": [\n");
    for (ci, cls) in hits.iter().enumerate() {
        let escaped_name = cls.name.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(
            "    {{\n      \"klass_addr\": \"0x{:x}\",\n      \"name\": \"{escaped_name}\",\n      \"methods\": [\n",
            cls.klass_addr
        ));
        for (mi, m) in cls.methods.iter().enumerate() {
            let comma = if mi + 1 < cls.methods.len() { "," } else { "" };
            out.push_str(&format!(
                "        {{\"method_info\": \"0x{:x}\", \"method_pointer\": \"0x{:x}\", \"invoker_pointer\": \"0x{:x}\", \"index\": \"0x{:x}\", \"param_count\": {}}}{comma}\n",
                m.method_info_addr, m.method_pointer, m.invoker_pointer, m.method_index, m.params_count
            ));
        }
        let c_comma = if ci + 1 < hits.len() { "," } else { "" };
        out.push_str(&format!("      ]\n    }}{c_comma}\n"));
    }
    out.push_str("  ]\n}\n");
    out
}

fn extract_json_str<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\": \"");
    let start = line.find(&needle)? + needle.len();
    let end = line[start..].find('"')?;
    Some(&line[start..start + end])
}

fn parse_hex_usize(s: &str) -> Option<usize> {
    usize::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

/// Parse a manifest previously written by [`format_v72_manifest_json`].
pub fn parse_v72_manifest_json(json: &str) -> Vec<V72Il2CppClassHit> {
    let mut classes = Vec::new();
    let mut cur_klass: Option<(usize, String, Vec<V72MethodEntry>)> = None;

    for raw_line in json.lines() {
        let line = raw_line.trim();
        if let Some(addr_s) = extract_json_str(line, "klass_addr") {
            if let Some((ka, name, methods)) = cur_klass.take() {
                classes.push(V72Il2CppClassHit {
                    klass_addr: ka,
                    name,
                    methods,
                });
            }
            if let Some(ka) = parse_hex_usize(addr_s) {
                cur_klass = Some((ka, String::new(), Vec::new()));
            }
        } else if let Some(name) = extract_json_str(line, "name") {
            if let Some((_, ref mut cur_name, _)) = cur_klass {
                *cur_name = name.to_string();
            }
        } else if line.contains("\"method_info\"") {
            if let (Some(mi_s), Some(fn_s), Some(inv_s), Some(idx_s)) = (
                extract_json_str(line, "method_info"),
                extract_json_str(line, "method_pointer"),
                extract_json_str(line, "invoker_pointer"),
                extract_json_str(line, "index"),
            ) {
                let pc = line
                    .find("\"param_count\": ")
                    .and_then(|p| {
                        let rest = &line[p + "\"param_count\": ".len()..];
                        let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
                        rest[..end].parse::<u8>().ok()
                    })
                    .unwrap_or(0);
                if let (Some(mi), Some(fp), Some(ip), Some(idx)) = (
                    parse_hex_usize(mi_s),
                    parse_hex_usize(fn_s),
                    parse_hex_usize(inv_s),
                    parse_hex_usize(idx_s),
                ) {
                    if let Some((_, _, ref mut methods)) = cur_klass {
                        methods.push(V72MethodEntry {
                            method_info_addr: mi,
                            method_pointer: fp,
                            invoker_pointer: ip,
                            method_index: idx as u32,
                            q28: 0,
                            params_count: pc,
                        });
                    }
                }
            }
        }
    }
    if let Some((ka, name, methods)) = cur_klass.take() {
        classes.push(V72Il2CppClassHit {
            klass_addr: ka,
            name,
            methods,
        });
    }
    classes
}
