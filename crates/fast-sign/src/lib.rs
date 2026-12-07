// SPDX-License-Identifier: AGPL-3.0-or-later
//! Release signatures of fast.
//!
//! **fastw.exe** carries its signature at the end, after the image: Windows
//! ignores bytes there. The trailer is `FASTSIG1`, the first 8 bytes of the
//! public key, the Ed25519 signature (64 bytes) and the length of what it
//! signs (u64), 88 bytes in all. What is signed is SHA-256 of the file up to
//! the trailer, with the two header fields Authenticode itself rewrites
//! (the checksum and the certificate table entry) read as zeros, so a
//! file signed here can still get an Authenticode signature afterwards.
//!
//! **A release** carries `SHA256SUMS` (`<hex>  <name>` per file) and
//! `SHA256SUMS.sig` (`fastsig1 <key id> <signature>`, hex).
//!
//! The keys that make an official build are listed in [`RELEASE_KEYS`]; a
//! self-built fast can add its own at build time with `FAST_RELEASE_KEY`
//! (64 hex digits), so its own releases verify too.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

pub const MAGIC: &[u8; 8] = b"FASTSIG1";
pub const TRAILER: usize = 8 + 8 + 64 + 8;
const FILE_CONTEXT: &[u8] = b"fast-release-1\0";
const SUMS_CONTEXT: &[u8] = b"fast-sums-1\0";
pub const SUMS: &str = "SHA256SUMS";
pub const SUMS_SIG: &str = "SHA256SUMS.sig";

/// Public keys of official fast releases (Ed25519, 32 bytes each).
/// kid 1: the release key of slnknrr.xyz (/api/licensing/release, RELSIGN).
pub const RELEASE_KEYS: &[[u8; 32]] = &[[
    0x6c, 0xbc, 0x6c, 0x25, 0xa8, 0xbc, 0xcb, 0x1f, 0x80, 0x61, 0x37, 0x91, 0xae, 0x97, 0xe7, 0xf8,
    0x5b, 0xe8, 0x10, 0x5f, 0x9b, 0x4c, 0x2f, 0x72, 0xfa, 0x68, 0x6c, 0xe8, 0x59, 0x21, 0x2e, 0xed,
]];

/// The keys this build trusts: the official ones and the build's own.
pub fn release_keys() -> Vec<[u8; 32]> {
    let mut v = RELEASE_KEYS.to_vec();
    if let Some(k) = option_env!("FAST_RELEASE_KEY").and_then(|h| from_hex::<32>(h.trim())) {
        v.push(k);
    }
    v
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// No signature: an own build.
    Unsigned,
    /// Signed by one of the trusted keys.
    Signed,
    /// Signed, by a key this build does not know.
    OtherKey,
    /// Signed, but the file is not what was signed: damaged or changed.
    Broken(String),
}

impl Status {
    pub fn describe(&self) -> String {
        match self {
            Status::Unsigned => "own build (unsigned)".into(),
            Status::Signed => "official build".into(),
            Status::OtherKey => "signed by a key this fast.exe does not know".into(),
            Status::Broken(why) => format!("damaged or modified ({why})"),
        }
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn from_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The PE header fields Authenticode rewrites, and where its certificates
/// start: (checksum offset, certificate entry offset, certificates).
fn pe_fields(b: &[u8]) -> Option<(usize, usize, Option<usize>)> {
    if b.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(b, 0x3c)? as usize;
    if b.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let opt = pe + 24;
    let dirs = match u16_at(b, opt)? {
        0x10b => opt + 96,
        0x20b => opt + 112,
        _ => return None,
    };
    let entry = dirs + 4 * 8;
    let at = u32_at(b, entry)? as usize;
    let size = u32_at(b, entry + 4)? as usize;
    let certs = (at > 0 && size > 0 && at <= b.len()).then_some(at);
    Some((opt + 64, entry, certs))
}

/// SHA-256 of `b`, the Authenticode fields read as zeros.
fn image_digest(b: &[u8], checksum: usize, entry: usize) -> [u8; 32] {
    let mut h = Sha256::new();
    let zero = [0u8; 8];
    let mut at = 0;
    for (start, len) in [(checksum, 4), (entry, 8)] {
        if start + len <= b.len() && start >= at {
            h.update(&b[at..start]);
            h.update(&zero[..len]);
            at = start + len;
        }
    }
    h.update(&b[at..]);
    h.finalize().into()
}

/// Where the trailer is: just before the certificates (allowing for the
/// padding Authenticode adds), or at the end.
fn find_trailer(b: &[u8]) -> Option<usize> {
    let (_, _, certs) = pe_fields(b)?;
    let end = certs.unwrap_or(b.len());
    (0..8).find_map(|pad| {
        let at = end.checked_sub(TRAILER + pad)?;
        let t = &b[at..at + TRAILER];
        let len = u64::from_le_bytes(t[80..88].try_into().ok()?) as usize;
        (&t[..8] == MAGIC && len == at).then_some(at)
    })
}

/// Check an executable's own signature.
pub fn verify_exe(b: &[u8], keys: &[[u8; 32]]) -> Status {
    let Some((checksum, entry, _)) = pe_fields(b) else {
        return Status::Broken("not a Windows program".into());
    };
    let Some(at) = find_trailer(b) else {
        return Status::Unsigned;
    };
    let t = &b[at..at + TRAILER];
    let id = &t[8..16];
    let Some(key) = keys.iter().find(|k| &k[..8] == id) else {
        return Status::OtherKey;
    };
    let sig = Signature::from_bytes(t[16..80].try_into().unwrap());
    let digest = image_digest(&b[..at], checksum, entry);
    let msg = [FILE_CONTEXT, &digest].concat();
    match VerifyingKey::from_bytes(key).map(|k| k.verify(&msg, &sig)) {
        Ok(Ok(())) => Status::Signed,
        _ => Status::Broken("the signature does not match the file".into()),
    }
}

/// Sign an executable: the same bytes with the trailer at the end (a
/// trailer already there is replaced).
pub fn sign_exe(b: &[u8], secret: &[u8; 32]) -> Result<Vec<u8>, String> {
    let (checksum, entry, certs) = pe_fields(b).ok_or("not a Windows program")?;
    if certs.is_some() {
        return Err("already signed with Authenticode: sign here first, then with signtool".into());
    }
    let body = match find_trailer(b) {
        Some(at) => &b[..at],
        None => b,
    };
    let key = SigningKey::from_bytes(secret);
    let digest = image_digest(body, checksum, entry);
    let sig = key.sign(&[FILE_CONTEXT, &digest].concat());
    let mut out = body.to_vec();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&key.verifying_key().to_bytes()[..8]);
    out.extend_from_slice(&sig.to_bytes());
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    Ok(out)
}

pub fn sha256_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

/// `SHA256SUMS` for these (name, bytes), sorted by name.
pub fn sums(files: &[(String, Vec<u8>)]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|(n, b)| format!("{}  {n}\n", sha256_hex(b)))
        .collect();
    lines.sort_by(|a, b| a[66..].cmp(&b[66..]));
    lines.concat()
}

pub fn sign_sums(sums: &[u8], secret: &[u8; 32]) -> String {
    let key = SigningKey::from_bytes(secret);
    let msg = [SUMS_CONTEXT, &Sha256::digest(sums)[..]].concat();
    format!(
        "fastsig1 {} {}\n",
        hex(&key.verifying_key().to_bytes()[..8]),
        hex(&key.sign(&msg).to_bytes())
    )
}

pub fn verify_sums(sums: &[u8], sig: &str, keys: &[[u8; 32]]) -> Status {
    let mut parts = sig.split_whitespace();
    let (Some("fastsig1"), Some(id), Some(s)) = (parts.next(), parts.next(), parts.next()) else {
        return Status::Broken(format!("{SUMS_SIG} is not a fast signature"));
    };
    let (Some(id), Some(s)) = (from_hex::<8>(id), from_hex::<64>(s)) else {
        return Status::Broken(format!("{SUMS_SIG} is not a fast signature"));
    };
    let Some(key) = keys.iter().find(|k| k[..8] == id) else {
        return Status::OtherKey;
    };
    let msg = [SUMS_CONTEXT, &Sha256::digest(sums)[..]].concat();
    match VerifyingKey::from_bytes(key).map(|k| k.verify(&msg, &Signature::from_bytes(&s))) {
        Ok(Ok(())) => Status::Signed,
        _ => Status::Broken(format!("{SUMS} does not match its signature")),
    }
}

/// Parse `SHA256SUMS`: (name, hex digest).
pub fn parse_sums(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (h, n) = l.split_once("  ")?;
            (h.len() == 64).then(|| (n.trim().to_string(), h.to_ascii_lowercase()))
        })
        .collect()
}

/// The public key of a secret key.
pub fn public_of(secret: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(secret).verifying_key().to_bytes()
}

// ---------- signing elsewhere: the hash goes out, the signature comes back ----------
//
// A release can be signed by a key that never reaches the build machine (a
// signing service): the build sends the hash with its context, the service
// returns Ed25519 over `context ‖ hash` (the context ends with a zero byte).

/// The context of an executable's signature, without its trailing zero.
pub const FILE_CONTEXT_NAME: &str = "fast-release-1";
/// The context of a `SHA256SUMS` signature, without its trailing zero.
pub const SUMS_CONTEXT_NAME: &str = "fast-sums-1";

/// What an executable's signature covers: the image hash (an old trailer
/// is not part of it).
pub fn exe_digest(b: &[u8]) -> Result<[u8; 32], String> {
    let (checksum, entry, certs) = pe_fields(b).ok_or("not a Windows program")?;
    if certs.is_some() {
        return Err("already signed with Authenticode: sign here first, then with signtool".into());
    }
    let body = match find_trailer(b) {
        Some(at) => &b[..at],
        None => b,
    };
    Ok(image_digest(body, checksum, entry))
}

/// The executable with a signature made elsewhere; checked against the key
/// before it is attached.
pub fn attach_exe(b: &[u8], public: &[u8; 32], sig: &[u8; 64]) -> Result<Vec<u8>, String> {
    let digest = exe_digest(b)?;
    let body = match find_trailer(b) {
        Some(at) => &b[..at],
        None => b,
    };
    let key = VerifyingKey::from_bytes(public).map_err(|_| "not an Ed25519 public key")?;
    key.verify(
        &[FILE_CONTEXT, &digest].concat(),
        &Signature::from_bytes(sig),
    )
    .map_err(|_| "the signature does not match this file and key")?;
    let mut out = body.to_vec();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&public[..8]);
    out.extend_from_slice(sig);
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    Ok(out)
}

/// The hash a `SHA256SUMS` signature covers.
pub fn sums_digest(sums: &[u8]) -> [u8; 32] {
    Sha256::digest(sums).into()
}

/// `SHA256SUMS.sig` for a signature made elsewhere; checked before it is written.
pub fn sums_sig_line(sums: &[u8], public: &[u8; 32], sig: &[u8; 64]) -> Result<String, String> {
    let key = VerifyingKey::from_bytes(public).map_err(|_| "not an Ed25519 public key")?;
    key.verify(
        &[SUMS_CONTEXT, &sums_digest(sums)[..]].concat(),
        &Signature::from_bytes(sig),
    )
    .map_err(|_| "the signature does not match SHA256SUMS and the key")?;
    Ok(format!("fastsig1 {} {}\n", hex(&public[..8]), hex(sig)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: [u8; 32] = [7; 32];

    /// A small fake PE32+: MZ, PE, optional header with data directories.
    fn exe(certs: Option<(u32, u32)>) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c] = 0x80;
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        let opt = 0x80 + 24;
        b[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        if let Some((at, size)) = certs {
            let e = opt + 112 + 32;
            b[e..e + 4].copy_from_slice(&at.to_le_bytes());
            b[e + 4..e + 8].copy_from_slice(&size.to_le_bytes());
        }
        for (i, x) in b[0x200..].iter_mut().enumerate() {
            *x = i as u8;
        }
        b
    }

    #[test]
    fn sign_and_verify_an_exe() {
        let keys = [public_of(&SECRET)];
        let plain = exe(None);
        assert_eq!(verify_exe(&plain, &keys), Status::Unsigned);
        let signed = sign_exe(&plain, &SECRET).unwrap();
        assert_eq!(signed.len(), plain.len() + TRAILER);
        assert_eq!(verify_exe(&signed, &keys), Status::Signed);
        assert_eq!(verify_exe(&signed, &[[1; 32]]), Status::OtherKey);
        // Signing again replaces the trailer.
        assert_eq!(sign_exe(&signed, &SECRET).unwrap(), signed);
        let mut changed = signed.clone();
        changed[0x300] ^= 1;
        assert!(matches!(verify_exe(&changed, &keys), Status::Broken(_)));
    }

    /// What a signing service does with the hash: Ed25519 over context ‖ 0 ‖ hash.
    fn sign_elsewhere(context: &str, hash: &[u8; 32]) -> [u8; 64] {
        let msg = [context.as_bytes(), &[0], hash].concat();
        SigningKey::from_bytes(&SECRET).sign(&msg).to_bytes()
    }

    #[test]
    fn signed_elsewhere_is_the_same_signature() {
        let public = public_of(&SECRET);
        let plain = exe(None);
        let d = exe_digest(&plain).unwrap();
        let attached = attach_exe(&plain, &public, &sign_elsewhere(FILE_CONTEXT_NAME, &d)).unwrap();
        assert_eq!(attached, sign_exe(&plain, &SECRET).unwrap());
        assert_eq!(exe_digest(&attached).unwrap(), d);
        // a signature of another file, context or key is refused
        assert!(attach_exe(&plain, &public, &sign_elsewhere(SUMS_CONTEXT_NAME, &d)).is_err());
        assert!(attach_exe(&plain, &[1; 32], &sign_elsewhere(FILE_CONTEXT_NAME, &d)).is_err());
        let sums = b"00  a.zip\n";
        let line = sums_sig_line(
            sums,
            &public,
            &sign_elsewhere(SUMS_CONTEXT_NAME, &sums_digest(sums)),
        )
        .unwrap();
        assert_eq!(line, sign_sums(sums, &SECRET));
        assert_eq!(verify_sums(sums, &line, &[public]), Status::Signed);
        assert!(
            sums_sig_line(
                sums,
                &public,
                &sign_elsewhere(FILE_CONTEXT_NAME, &sums_digest(sums))
            )
            .is_err()
        );
    }

    #[test]
    fn authenticode_afterwards_keeps_it_valid() {
        let keys = [public_of(&SECRET)];
        let mut b = sign_exe(&exe(None), &SECRET).unwrap();
        // What signtool does: pad to 8, append certificates, point the
        // header at them, rewrite the checksum.
        while b.len() % 8 != 0 {
            b.push(0);
        }
        let at = b.len() as u32;
        b.extend_from_slice(&[0xAA; 40]);
        let e = 0x80 + 24 + 112 + 32;
        b[e..e + 4].copy_from_slice(&at.to_le_bytes());
        b[e + 4..e + 8].copy_from_slice(&40u32.to_le_bytes());
        let c = 0x80 + 24 + 64;
        b[c..c + 4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        assert_eq!(verify_exe(&b, &keys), Status::Signed);
        assert!(
            sign_exe(&b, &SECRET).is_err(),
            "Authenticode first is refused"
        );
    }

    #[test]
    fn sums_round_trip() {
        let keys = [public_of(&SECRET)];
        let files = vec![
            ("fastw.exe".to_string(), b"w".to_vec()),
            ("fast.exe".to_string(), b"c".to_vec()),
        ];
        let s = sums(&files);
        assert!(s.lines().next().unwrap().ends_with("  fast.exe"));
        let sig = sign_sums(s.as_bytes(), &SECRET);
        assert_eq!(verify_sums(s.as_bytes(), &sig, &keys), Status::Signed);
        let mut bad = s.clone().into_bytes();
        bad[0] ^= 1;
        assert!(matches!(verify_sums(&bad, &sig, &keys), Status::Broken(_)));
        assert_eq!(parse_sums(&s)[1].0, "fastw.exe");
        assert!(matches!(
            verify_sums(s.as_bytes(), "junk", &keys),
            Status::Broken(_)
        ));
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(from_hex::<2>("0aff"), Some([10, 255]));
        assert_eq!(from_hex::<2>("0af"), None);
        assert_eq!(hex(&[1, 171]), "01ab");
    }
}
