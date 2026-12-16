use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rsa::pkcs1v15::{Pkcs1v15Encrypt, SigningKey};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use rsa::signature::{SignatureEncoding, Signer};
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha2::Sha256;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Standard 64-bit Mersenne Twister (MT19937-64) used for session XOR key derivation.
pub struct Mt19937_64 {
    mt: [u64; 312],
    index: usize,
}

impl Mt19937_64 {
    const N: usize = 312;
    const M: usize = 156;
    const MATRIX_A: u64 = 0xB502_6F5A_A966_19E9;
    const UPPER_MASK: u64 = 0xFFFF_FFFF_8000_0000;
    const LOWER_MASK: u64 = 0x7FFF_FFFF;

    /// Initialize MT19937-64 with a 64-bit seed.
    pub fn new(seed: u64) -> Self {
        let mut out = Self {
            mt: [0u64; Self::N],
            index: Self::N,
        };
        out.set_seed(seed);
        out
    }

    /// Re-seed the generator state.
    pub fn set_seed(&mut self, seed: u64) {
        self.mt[0] = seed;
        for i in 1..Self::N {
            let prev = self.mt[i - 1];
            self.mt[i] = 6_364_136_223_846_793_005_u64
                .wrapping_mul(prev ^ (prev >> 62))
                .wrapping_add(i as u64);
        }
        self.index = Self::N;
    }

    /// Generate the next 64-bit pseudo-random integer.
    pub fn next_u64(&mut self) -> u64 {
        if self.index >= Self::N {
            for i in 0..Self::N {
                let x = (self.mt[i] & Self::UPPER_MASK)
                    | (self.mt[(i + 1) % Self::N] & Self::LOWER_MASK);
                let mut x_a = x >> 1;
                if (x & 1) != 0 {
                    x_a ^= Self::MATRIX_A;
                }
                self.mt[i] = self.mt[(i + Self::M) % Self::N] ^ x_a;
            }
            self.index = 0;
        }

        let mut y = self.mt[self.index];
        self.index += 1;

        y ^= (y >> 29) & 0x5555_5555_5555_5555;
        y ^= (y << 17) & 0x71D6_7FFF_EDA6_0000;
        y ^= (y << 37) & 0xFFF7_EEE0_0000_0000;
        y ^= y >> 43;
        y
    }
}

/// Derive the 4096-byte session XOR key from a 64-bit token seed.
pub fn derive_session_xor_key(seed: u64) -> [u8; 4096] {
    let mut mt = Mt19937_64::new(seed);
    let second_seed = mt.next_u64();
    mt.set_seed(second_seed);
    let _ = mt.next_u64();

    let mut key = [0u8; 4096];
    for chunk in key.chunks_exact_mut(8) {
        chunk.copy_from_slice(&mt.next_u64().to_be_bytes());
    }
    key
}

/// Compute the 32-bit BKDR ability name hash (`acc = acc * 131 + byte`) required by `AbilityControlBlock`.
pub fn ability_hash(name: &str) -> u32 {
    let mut acc: i32 = 0;
    for b in name.bytes() {
        acc = acc.wrapping_mul(131).wrapping_add(i32::from(b));
    }
    acc as u32
}

/// Resolve or initialize a user-managed keys directory (`TEYVAT_KEYS_DIR`, `./keys`, or
/// `~/.local/share/teyvat-chronicle/keys`), generating a fresh server `SigningKey.der` if absent.
pub fn resolve_or_init_keys_dir() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("TEYVAT_KEYS_DIR") {
        let p = PathBuf::from(explicit);
        if p.is_dir() {
            return Some(p);
        }
    }
    let local = PathBuf::from("keys");
    if local.is_dir() {
        return Some(local);
    }
    let managed = env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join(".local/share/teyvat-chronicle/keys"))?;
    let _ = fs::create_dir_all(managed.join("game_keys"));

    let sign_path = managed.join("SigningKey.der");
    if !sign_path.is_file() {
        let mut rng = rand_08::thread_rng();
        if let Ok(priv_key) = RsaPrivateKey::new(&mut rng, 2048) {
            if let Ok(doc) = priv_key.to_pkcs8_der() {
                let _ = fs::write(&sign_path, doc.as_bytes());
            }
            let pub_key = RsaPublicKey::from(&priv_key);
            if let Ok(pub_doc) = pub_key.to_public_key_der() {
                for id in [2u32, 3, 4, 5] {
                    let target = managed.join("game_keys").join(format!("{id}_Pub.der"));
                    if !target.is_file() {
                        let _ = fs::write(&target, pub_doc.as_bytes());
                    }
                }
            }
        }
    }
    let dispatch_seed_path = managed.join("dispatchSeed.bin");
    if !dispatch_seed_path.is_file() {
        let seed_val = 0x4348_524F_4E49_434Cu64;
        let _ = fs::write(&dispatch_seed_path, seed_val.to_be_bytes());
    }
    let dispatch_key_path = managed.join("dispatchKey.bin");
    if !dispatch_key_path.is_file() {
        let key = derive_session_xor_key(0x4348_524F_4E49_434C);
        let _ = fs::write(&dispatch_key_path, key);
    }

    Some(managed)
}

/// Load the 4096-byte dispatch XOR key from `keys_dir/dispatchKey.bin` (or deterministic fallback).
pub fn load_dispatch_xor_key(keys_dir: Option<&Path>) -> Vec<u8> {
    if let Some(dir) = keys_dir {
        if let Ok(bytes) = fs::read(dir.join("dispatchKey.bin")) {
            if !bytes.is_empty() {
                return bytes;
            }
        }
    }
    derive_session_xor_key(0x4348_524F_4E49_434C).to_vec()
}

/// Complete the 4.0 `GetPlayerTokenReq/Rsp` RSA seed exchange:
/// decrypt `client_rand_key` with `SigningKey.der` -> `client_seed`, compute `encrypt_seed ^ client_seed`,
/// encrypt with `{key_id}_Pub.der` -> `server_rand_key`, and sign with `SigningKey.der` (`SHA256withRSA`).
pub fn exchange_token_seed_rsa(
    client_rand_key_b64: &str,
    key_id: u32,
    encrypt_seed: u64,
    keys_dir: &Path,
) -> Option<(String, String)> {
    let sign_der = fs::read(keys_dir.join("SigningKey.der")).ok()?;
    let pub_der = fs::read(keys_dir.join("game_keys").join(format!("{key_id}_Pub.der"))).ok()?;

    let priv_key = RsaPrivateKey::from_pkcs8_der(&sign_der).ok()?;
    let pub_key = RsaPublicKey::from_public_key_der(&pub_der).ok()?;

    let encrypted_client_seed = BASE64.decode(client_rand_key_b64.trim()).ok()?;
    let plain = priv_key
        .decrypt(Pkcs1v15Encrypt, &encrypted_client_seed)
        .ok()?;
    if plain.len() < 8 {
        return None;
    }
    let client_seed = u64::from_be_bytes([
        plain[0], plain[1], plain[2], plain[3], plain[4], plain[5], plain[6], plain[7],
    ]);

    let xored_bytes = (encrypt_seed ^ client_seed).to_be_bytes();
    let mut rng = rand_08::thread_rng();
    let encrypted_server_seed = pub_key
        .encrypt(&mut rng, Pkcs1v15Encrypt, &xored_bytes)
        .ok()?;

    let signing_key = SigningKey::<Sha256>::new(priv_key);
    let signature = signing_key.sign(&xored_bytes);

    Some((
        BASE64.encode(encrypted_server_seed),
        BASE64.encode(signature.to_bytes()),
    ))
}
