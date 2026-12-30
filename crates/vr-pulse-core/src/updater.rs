use crate::error::DomainError;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const GITHUB_OWNER: &str = "moracabanas";
pub const GITHUB_REPO: &str = "vr-pulse";
pub const RELEASE_PUBLIC_KEY_HEX: &str =
    "a5a8ac8fc26a172480b5aea73f2721311c178cefff7d0e2d7692ae5397c942bc";

pub fn latest_manifest_url() -> String {
    format!("https://github.com/{GITHUB_OWNER}/{GITHUB_REPO}/releases/latest/download/latest.json")
}

pub fn latest_signature_url() -> String {
    format!(
        "https://github.com/{GITHUB_OWNER}/{GITHUB_REPO}/releases/latest/download/latest.json.sig"
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub tag: String,
    pub installer_url: String,
    pub installer_sha256: String,
    pub published_at: String,
    pub notes_es: Option<String>,
    pub notes_en: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateAvailability {
    UpToDate,
    Available(UpdateManifest),
}

pub fn verify_manifest_signature(
    manifest_bytes: &[u8],
    signature_b64: &str,
    public_key_hex: &str,
) -> Result<(), DomainError> {
    let key_bytes = decode_hex_32(public_key_hex)?;
    let verifying_key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|err| DomainError::Update(format!("invalid public key: {err}")))?;
    let sig_bytes = STANDARD
        .decode(signature_b64.trim())
        .map_err(|err| DomainError::Update(format!("invalid signature base64: {err}")))?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| DomainError::Update("signature must be 64 bytes".to_owned()))?;
    let signature = Signature::from_bytes(&sig_arr);
    verifying_key
        .verify(manifest_bytes, &signature)
        .map_err(|err| DomainError::Update(format!("Ed25519 signature mismatch: {err}")))
}

pub fn verify_sha256(payload: &[u8], expected_hex: &str) -> Result<(), DomainError> {
    let digest = Sha256::digest(payload);
    let actual_hex = encode_hex(&digest);
    if !actual_hex.eq_ignore_ascii_case(expected_hex.trim()) {
        return Err(DomainError::Update(format!(
            "SHA-256 mismatch: expected {}, got {}",
            expected_hex.trim(),
            actual_hex
        )));
    }
    Ok(())
}

pub fn evaluate_signed_manifest(
    current_version_str: &str,
    manifest_bytes: &[u8],
    signature_b64: &str,
    public_key_hex: &str,
) -> Result<UpdateAvailability, DomainError> {
    verify_manifest_signature(manifest_bytes, signature_b64, public_key_hex)?;
    let manifest: UpdateManifest = serde_json::from_slice(manifest_bytes)
        .map_err(|err| DomainError::Update(format!("invalid latest.json: {err}")))?;
    let current = Version::parse(current_version_str.trim_start_matches('v'))
        .map_err(|err| DomainError::Update(format!("invalid current version: {err}")))?;
    let remote = Version::parse(manifest.version.trim_start_matches('v'))
        .map_err(|err| DomainError::Update(format!("invalid remote version: {err}")))?;
    if !manifest.installer_url.starts_with("https://github.com/") {
        return Err(DomainError::Update(
            "installer URL must point to https://github.com/".to_owned(),
        ));
    }
    if remote > current {
        Ok(UpdateAvailability::Available(manifest))
    } else {
        Ok(UpdateAvailability::UpToDate)
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

fn decode_hex_32(input: &str) -> Result<[u8; 32], DomainError> {
    let trimmed = input.trim();
    if trimmed.len() != 64 {
        return Err(DomainError::Update(
            "public key must be 64 hex chars".to_owned(),
        ));
    }
    let mut out = [0u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        let start = index * 2;
        let pair = trimmed
            .get(start..start + 2)
            .ok_or_else(|| DomainError::Update("hex slice out of range".to_owned()))?;
        *slot = u8::from_str_radix(pair, 16)
            .map_err(|err| DomainError::Update(format!("invalid hex byte: {err}")))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn signed_newer_manifest_is_accepted_and_tampered_is_rejected() {
        let signing_key = SigningKey::from_bytes(&[0x42u8; 32]);
        let pub_hex = encode_hex(signing_key.verifying_key().as_bytes());
        let manifest = UpdateManifest {
            version: "0.2.0".to_owned(),
            tag: "v0.2.0".to_owned(),
            installer_url:
                "https://github.com/moracabanas/vr-pulse/releases/download/v0.2.0/vr-pulse-setup-x64.exe"
                    .to_owned(),
            installer_sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                .to_owned(),
            published_at: "2026-12-30T05:00:00Z".to_owned(),
            notes_es: Some("Mejoras".to_owned()),
            notes_en: Some("Improvements".to_owned()),
        };
        let payload = serde_json::to_vec(&manifest).unwrap();
        let sig_b64 = STANDARD.encode(signing_key.sign(&payload).to_bytes());

        let avail = evaluate_signed_manifest("0.1.0", &payload, &sig_b64, &pub_hex).unwrap();
        assert_eq!(avail, UpdateAvailability::Available(manifest.clone()));

        let same = evaluate_signed_manifest("0.2.0", &payload, &sig_b64, &pub_hex).unwrap();
        assert_eq!(same, UpdateAvailability::UpToDate);

        let mut tampered = payload.clone();
        tampered[0] ^= 0xFF;
        assert!(evaluate_signed_manifest("0.1.0", &tampered, &sig_b64, &pub_hex).is_err());

        assert!(verify_sha256(b"", &manifest.installer_sha256).is_ok());
        assert!(verify_sha256(b"tampered", &manifest.installer_sha256).is_err());
    }
}
