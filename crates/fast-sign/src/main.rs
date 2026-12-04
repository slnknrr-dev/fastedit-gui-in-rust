// SPDX-License-Identifier: AGPL-3.0-or-later
//! fast-sign: keys and signatures for fast releases.
//!
//! ```text
//! fast-sign keypair FILE          a new secret key (hex) in FILE; prints the public key
//! fast-sign sign KEYFILE EXE...   sign executables in place (before any Authenticode)
//! fast-sign sums KEYFILE DIR      write SHA256SUMS and SHA256SUMS.sig for the files in DIR
//! fast-sign verify [--key HEX] PATH...   an executable, or a folder with SHA256SUMS
//! ```
//!
//! Keep the secret key outside every repository.

use std::path::Path;
use std::process::ExitCode;

use fast_sign::*;

fn read_secret(path: &Path) -> Result<[u8; 32], String> {
    let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    from_hex::<32>(t.trim()).ok_or(format!("{}: not a fast-sign secret key", path.display()))
}

fn keypair(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Err(format!(
            "{} exists; a new key would replace it",
            path.display()
        ));
    }
    let mut secret = [0u8; 32];
    getrandom::getrandom(&mut secret).map_err(|e| e.to_string())?;
    std::fs::write(path, format!("{}\n", hex(&secret))).map_err(|e| e.to_string())?;
    println!("{}", hex(&public_of(&secret)));
    secret.fill(0);
    Ok(())
}

fn sign(key: &Path, exes: &[String]) -> Result<(), String> {
    let secret = read_secret(key)?;
    for e in exes {
        let b = std::fs::read(e).map_err(|x| format!("{e}: {x}"))?;
        let signed = sign_exe(&b, &secret).map_err(|x| format!("{e}: {x}"))?;
        std::fs::write(e, signed).map_err(|x| format!("{e}: {x}"))?;
        println!("signed {e}");
    }
    Ok(())
}

fn sums_of(key: &Path, dir: &Path) -> Result<(), String> {
    let secret = read_secret(key)?;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_file() || name == SUMS || name == SUMS_SIG {
            continue;
        }
        files.push((
            name,
            std::fs::read(entry.path()).map_err(|e| e.to_string())?,
        ));
    }
    let s = sums(&files);
    std::fs::write(dir.join(SUMS), &s).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(SUMS_SIG), sign_sums(s.as_bytes(), &secret))
        .map_err(|e| e.to_string())?;
    print!("{s}");
    Ok(())
}

fn verify(keys: &[[u8; 32]], paths: &[String]) -> Result<bool, String> {
    let mut ok = true;
    for p in paths {
        let path = Path::new(p);
        if path.is_dir() {
            let s = std::fs::read(path.join(SUMS)).map_err(|e| format!("{p}: {SUMS}: {e}"))?;
            let sig = std::fs::read_to_string(path.join(SUMS_SIG)).unwrap_or_default();
            let st = verify_sums(&s, &sig, keys);
            println!("{p}\\{SUMS}: {}", st.describe());
            ok &= st == Status::Signed;
            for (name, want) in parse_sums(&String::from_utf8_lossy(&s)) {
                let got = std::fs::read(path.join(&name)).map(|b| sha256_hex(&b));
                let good = got.as_deref().ok() == Some(want.as_str());
                println!("  {name}: {}", if good { "OK" } else { "DIFFERS" });
                ok &= good;
            }
        } else {
            let b = std::fs::read(path).map_err(|e| format!("{p}: {e}"))?;
            let st = verify_exe(&b, keys);
            println!("{p}: {}", st.describe());
            ok &= st == Status::Signed;
        }
    }
    Ok(ok)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["keypair", f] => keypair(Path::new(f)).map(|_| true),
        ["sign", k, exes @ ..] if !exes.is_empty() => sign(Path::new(k), &args[2..]).map(|_| true),
        ["sums", k, d] => sums_of(Path::new(k), Path::new(d)).map(|_| true),
        ["verify", "--key", k, rest @ ..] if !rest.is_empty() => match from_hex::<32>(k) {
            Some(key) => {
                let mut keys = release_keys();
                keys.push(key);
                verify(&keys, &args[3..])
            }
            None => Err("--key is 64 hex digits".into()),
        },
        ["verify", rest @ ..] if !rest.is_empty() => verify(&release_keys(), &args[1..]),
        _ => Err("usage: fast-sign keypair FILE | sign KEYFILE EXE... | sums KEYFILE DIR | verify [--key HEX] PATH...".into()),
    };
    match r {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("fast-sign: {e}");
            ExitCode::from(2)
        }
    }
}
