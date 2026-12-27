//! The PIN's hash: argon2id, as a PHC string (`$argon2id$v=19$m=65536,t=3,p=1$<salt>$<hash>`), so that
//! what is kept says how it was made.

use argon2::{Algorithm, Argon2, Params, Version};

use super::b64;

const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 1;
const LEN: usize = 32;

/// The hash of `pin` with `salt`, of 8 bytes or more.
///
/// # Errors
/// When the salt is shorter.
pub fn hash(pin: &str, salt: &[u8]) -> Result<String, String> {
    let hash = derive(pin, salt, (MEMORY_KIB, PASSES, LANES), LEN).ok_or("the PIN could not be hashed")?;
    let plain = |data: &[u8]| b64::encode(data).trim_end_matches('=').to_string();
    Ok(format!("$argon2id$v=19$m={MEMORY_KIB},t={PASSES},p={LANES}${}${}", plain(salt), plain(&hash)))
}

/// Whether `pin` is the one `kept` was made from. A text that is no such hash is nobody's.
pub fn verify(kept: &str, pin: &str) -> bool {
    let parts: Vec<&str> = kept.split('$').collect();
    let ["", "argon2id", "v=19", params, salt, want] = parts[..] else { return false };
    let mut fields = params.split(',');
    let mut field = |name: &str| fields.next()?.strip_prefix(name)?.parse::<u32>().ok();
    let (Some(memory), Some(passes), Some(lanes)) = (field("m="), field("t="), field("p=")) else { return false };
    // bounds what a damaged entry can cost
    if memory > 1024 * 1024 || passes > 16 || lanes > 16 {
        return false;
    }
    let (Ok(salt), Ok(want)) = (b64::decode(salt), b64::decode(want)) else { return false };
    if want.len() < 16 {
        return false;
    }
    let Some(got) = derive(pin, &salt, (memory, passes, lanes), want.len()) else { return false };
    // every byte is compared, whatever the outcome
    got.iter().zip(&want).fold(0u8, |differs, (a, b)| differs | (a ^ b)) == 0
}

fn derive(pin: &str, salt: &[u8], (memory, passes, lanes): (u32, u32, u32), len: usize) -> Option<Vec<u8>> {
    let params = Params::new(memory, passes, lanes, Some(len)).ok()?;
    let mut out = vec![0u8; len];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(pin.as_bytes(), salt, &mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{hash, verify};

    #[test]
    fn a_pin_is_known_by_its_hash_and_nothing_else_is() {
        let kept = hash("402711", b"FAKEsaltFAKEsalt").unwrap_or_default();
        assert!(kept.starts_with("$argon2id$v=19$m=65536,t=3,p=1$RkFLRXNhbHRGQUtFc2FsdA$"), "{kept}");
        assert!(verify(&kept, "402711"));
        assert!(!verify(&kept, "402712"));
        for damaged in ["", "402711", "$argon2id$v=19$m=65536,t=3,p=1$RkFL$", &kept.replace("t=3", "t=99")] {
            assert!(!verify(damaged, "402711"), "{damaged}");
        }
    }
}
