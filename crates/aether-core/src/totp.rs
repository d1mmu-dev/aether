//! Two-factor sign-in codes (M8, D-391; upstream `services/users/credentials.ts`): authenticator
//! codes (TOTP, RFC 6238: HMAC-SHA1, six digits, 30-second steps, one step either side for clock
//! drift) and one-use recovery codes (sixteen hex characters, stored only as SHA-256 hashes).

use rand::RngCore;
use sha1::{Digest, Sha1};
use subtle::ConstantTimeEq;

/// How long one code lasts.
pub const STEP_SECS: i64 = 30;
/// How many recovery codes a list holds.
pub const RECOVERY_CODES: usize = 10;

/// A new 160-bit secret (RFC 4226 recommends at least 128 bits).
pub fn new_secret() -> Vec<u8> {
    let mut secret = vec![0u8; 20];
    rand::thread_rng().fill_bytes(&mut secret);
    secret
}

/// The secret as authenticator apps take it: base32 without padding.
pub fn secret_text(secret: &[u8]) -> String {
    data_encoding::BASE32_NOPAD.encode(secret)
}

/// The secret from its text form.
pub fn secret_from_text(text: &str) -> Option<Vec<u8>> {
    data_encoding::BASE32_NOPAD
        .decode(text.trim().to_ascii_uppercase().as_bytes())
        .ok()
}

/// The `otpauth://` address a QR code carries. `account` is the username.
pub fn otpauth_url(secret: &[u8], account: &str) -> String {
    let label: String = form_urlencoded_component(&format!("Aether:{account}"));
    format!(
        "otpauth://totp/{label}?secret={}&issuer=Aether&algorithm=SHA1&digits=6&period=30",
        secret_text(secret)
    )
}

fn form_urlencoded_component(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b':' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..20].copy_from_slice(&Sha1::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha1::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha1::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

/// The six-digit code for `step` (RFC 4226 HOTP with the step as the counter).
pub fn code_at(secret: &[u8], step: i64) -> String {
    let mac = hmac_sha1(secret, &step.to_be_bytes());
    let offset = usize::from(mac[19] & 0x0f);
    let bin = u32::from_be_bytes([
        mac[offset],
        mac[offset + 1],
        mac[offset + 2],
        mac[offset + 3],
    ]) & 0x7fff_ffff;
    format!("{:06}", bin % 1_000_000)
}

/// The step `code` belongs to at `now_unix` (one step either side allowed), so it can be spent.
pub fn matching_step(secret: &[u8], code: &str, now_unix: i64) -> Option<i64> {
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now = now_unix.div_euclid(STEP_SECS);
    // Every candidate is computed, so the time taken does not tell which one matched.
    let mut found = None;
    for step in [now - 1, now, now + 1] {
        if bool::from(code_at(secret, step).as_bytes().ct_eq(code.as_bytes())) {
            found = Some(step);
        }
    }
    found
}

/// A code as a person types or pastes it: spaces and dashes dropped, a recovery code in upper case.
pub fn normalize(typed: &str) -> String {
    let bare: String = typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if is_recovery_shaped(&bare) {
        bare.to_ascii_uppercase()
    } else {
        bare
    }
}

/// Sixteen hex characters (or eight, upstream's older lists): never an authenticator code.
pub fn is_recovery_shaped(code: &str) -> bool {
    matches!(code.len(), 8 | 16) && code.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A recovery code's stored form.
pub fn recovery_hash(code: &str) -> String {
    hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
        code.to_ascii_uppercase().as_bytes(),
    ))
}

/// Ten new recovery codes to show once, and their hashes to keep.
pub fn new_recovery_codes() -> (Vec<String>, Vec<String>) {
    (0..RECOVERY_CODES)
        .map(|_| {
            let mut bytes = [0u8; 8];
            rand::thread_rng().fill_bytes(&mut bytes);
            let code = hex::encode_upper(bytes);
            let hash = recovery_hash(&code);
            (code, hash)
        })
        .unzip()
}

/// Takes `code` out of `hashes` if it is there (compared in constant time). True when it was.
pub fn spend_recovery(hashes: &mut Vec<String>, code: &str) -> bool {
    let wanted = recovery_hash(code);
    let mut at = None;
    for (i, h) in hashes.iter().enumerate() {
        if bool::from(h.as_bytes().ct_eq(wanted.as_bytes())) {
            at = Some(i);
        }
    }
    at.map(|i| hashes.remove(i)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 appendix B, SHA-1 secret "12345678901234567890" (eight-digit values, last six kept).
    #[test]
    fn rfc_6238_vectors() {
        let secret = b"12345678901234567890";
        for (time, eight) in [
            (59, "94287082"),
            (1_111_111_109, "07081804"),
            (1_234_567_890, "89005924"),
            (2_000_000_000, "69279037"),
            (20_000_000_000, "65353130"),
        ] {
            assert_eq!(code_at(secret, time / STEP_SECS), eight[2..], "{time}");
        }
    }

    #[test]
    fn a_code_matches_its_step_and_one_either_side_only() {
        let secret = new_secret();
        let now = 1_700_000_000;
        let step = now / STEP_SECS;
        for drift in [-1, 0, 1] {
            let code = code_at(&secret, step + drift);
            assert_eq!(matching_step(&secret, &code, now), Some(step + drift));
        }
        assert_eq!(
            matching_step(&secret, &code_at(&secret, step + 2), now),
            None
        );
        assert_eq!(matching_step(&secret, "12a456", now), None);
    }

    #[test]
    fn typed_codes_are_normalized_and_recovery_codes_spent_once() {
        assert_eq!(normalize(" 123 456\n"), "123456");
        assert_eq!(normalize("abcd-ef01-2345-6789"), "ABCDEF0123456789");
        assert!(!is_recovery_shaped("123456"));
        let (codes, mut hashes) = new_recovery_codes();
        assert_eq!(codes.len(), RECOVERY_CODES);
        assert!(codes.iter().all(|c| c.len() == 16 && is_recovery_shaped(c)));
        assert!(spend_recovery(&mut hashes, &codes[3].to_ascii_lowercase()));
        assert!(!spend_recovery(&mut hashes, &codes[3]));
        assert_eq!(hashes.len(), RECOVERY_CODES - 1);
    }

    #[test]
    fn the_address_names_the_account_and_issuer() {
        let url = otpauth_url(&[0u8; 20], "Ana Maria");
        assert!(url.starts_with("otpauth://totp/Aether:Ana%20Maria?secret=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&issuer=Aether"), "{url}");
    }
}
