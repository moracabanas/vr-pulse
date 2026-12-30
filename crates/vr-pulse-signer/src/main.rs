use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

fn encode_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

fn decode_hex_32(input: &str) -> Result<[u8; 32], String> {
    let trimmed = input.trim();
    if trimmed.len() != 64 {
        return Err(format!("expected 64 hex chars, got {}", trimmed.len()));
    }
    let mut out = [0u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        let start = index * 2;
        let pair = trimmed
            .get(start..start + 2)
            .ok_or_else(|| "invalid hex slice".to_owned())?;
        *slot = u8::from_str_radix(pair, 16)
            .map_err(|err| format!("invalid hex at byte {index}: {err}"))?;
    }
    Ok(out)
}

fn parse_signing_key(raw: &str) -> Result<SigningKey, String> {
    let trimmed = raw.trim();
    let decoded = STANDARD
        .decode(trimmed)
        .map_err(|err| format!("invalid base64 signing key: {err}"))?;
    let bytes: [u8; 32] = decoded
        .try_into()
        .map_err(|_| "signing key must decode to exactly 32 bytes".to_owned())?;
    Ok(SigningKey::from_bytes(&bytes))
}

fn run_keygen(private_out: Option<PathBuf>) -> Result<(), String> {
    let signing_key = SigningKey::generate(&mut OsRng);
    let verifying_key = signing_key.verifying_key();
    let private_b64 = STANDARD.encode(signing_key.to_bytes());
    let public_hex = encode_hex(verifying_key.as_bytes());

    if let Some(path) = private_out {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("failed creating key directory: {err}"))?;
        }
        fs::write(&path, format!("{private_b64}\n"))
            .map_err(|err| format!("failed writing private key file: {err}"))?;
        println!("PRIVATE_KEY_SAVED={}", path.display());
    } else {
        println!("PRIVATE_KEY_B64={private_b64}");
    }
    println!("PUBLIC_KEY_HEX={public_hex}");
    Ok(())
}

fn run_sign(input_path: &PathBuf, output_path: &PathBuf, env_var: &str) -> Result<(), String> {
    let raw_key =
        env::var(env_var).map_err(|_| format!("environment variable {env_var} is not set"))?;
    let signing_key = parse_signing_key(&raw_key)?;
    let payload = fs::read(input_path)
        .map_err(|err| format!("failed reading {}: {err}", input_path.display()))?;
    let signature: Signature = signing_key.sign(&payload);
    let sig_b64 = STANDARD.encode(signature.to_bytes());
    fs::write(output_path, format!("{sig_b64}\n"))
        .map_err(|err| format!("failed writing {}: {err}", output_path.display()))?;
    println!(
        "SIGNED={} -> {}",
        input_path.display(),
        output_path.display()
    );
    Ok(())
}

fn run_verify(input_path: &PathBuf, sig_path: &PathBuf, pub_hex: &str) -> Result<(), String> {
    let key_bytes = decode_hex_32(pub_hex)?;
    let verifying_key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|err| format!("invalid Ed25519 public key: {err}"))?;
    let payload = fs::read(input_path)
        .map_err(|err| format!("failed reading {}: {err}", input_path.display()))?;
    let sig_raw = fs::read_to_string(sig_path)
        .map_err(|err| format!("failed reading {}: {err}", sig_path.display()))?;
    let sig_bytes = STANDARD
        .decode(sig_raw.trim())
        .map_err(|err| format!("invalid base64 signature: {err}"))?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "signature must decode to 64 bytes".to_owned())?;
    let signature = Signature::from_bytes(&sig_arr);
    verifying_key
        .verify(&payload, &signature)
        .map_err(|err| format!("signature verification failed: {err}"))?;
    println!("VERIFIED_OK={}", input_path.display());
    Ok(())
}

fn run_sha256(input_path: &PathBuf) -> Result<(), String> {
    let payload = fs::read(input_path)
        .map_err(|err| format!("failed reading {}: {err}", input_path.display()))?;
    let digest = Sha256::digest(&payload);
    println!("{}", encode_hex(&digest));
    Ok(())
}

fn dispatch(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("keygen") => {
            let out_path = if args.get(1).map(String::as_str) == Some("--out") {
                args.get(2).map(PathBuf::from)
            } else {
                None
            };
            run_keygen(out_path)
        }
        Some("sign") => {
            let input = PathBuf::from(
                args.get(1)
                    .ok_or_else(|| "usage: sign <input> <output> [ENV_VAR]".to_owned())?,
            );
            let output = PathBuf::from(
                args.get(2)
                    .ok_or_else(|| "usage: sign <input> <output> [ENV_VAR]".to_owned())?,
            );
            let env_var = args
                .get(3)
                .map(String::as_str)
                .unwrap_or("VR_PULSE_SIGNING_KEY");
            run_sign(&input, &output, env_var)
        }
        Some("verify") => {
            let input = PathBuf::from(
                args.get(1)
                    .ok_or_else(|| "usage: verify <input> <sig> <pub_hex>".to_owned())?,
            );
            let sig = PathBuf::from(
                args.get(2)
                    .ok_or_else(|| "usage: verify <input> <sig> <pub_hex>".to_owned())?,
            );
            let pub_hex = args
                .get(3)
                .ok_or_else(|| "usage: verify <input> <sig> <pub_hex>".to_owned())?;
            run_verify(&input, &sig, pub_hex)
        }
        Some("sha256") => {
            let input = PathBuf::from(
                args.get(1)
                    .ok_or_else(|| "usage: sha256 <input>".to_owned())?,
            );
            run_sha256(&input)
        }
        _ => Err("commands: keygen [--out <path>] | sign <in> <out> [env] | verify <in> <sig> <pub_hex> | sha256 <in>".to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("vr-pulse-signer error: {message}");
            ExitCode::FAILURE
        }
    }
}
