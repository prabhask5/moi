//! Passkeys (WebAuthn Level 2, RP side): making one, and checking what one signed.
//!
//! Spec: ARCHITECTURE.md § The connector (Passkeys). moi asks for no attestation: it trusts the
//! passkey a person makes on their own device with the one-time link or while signed in, not a
//! vendor's certificate. Every ceremony needs user verification (Face ID, Touch ID or the device's
//! passcode), its own challenge, made by moi for one purpose and used once, the origin of moi's
//! page, and the hash of moi's host name. Keys are ES256 (P-256), EdDSA (Ed25519) or RS256; the
//! signature is checked with ring.

use ring::signature;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use super::b64;
use super::cbor::{self, Value};

/// COSE algorithm numbers moi takes.
pub const ES256: i64 = -7;
pub const EDDSA: i64 = -8;
pub const RS256: i64 = -257;

/// A passkey moi keeps: what checks its signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    /// Its id, base64url.
    pub id: String,
    /// Its COSE key, as the authenticator gave it.
    pub key: Vec<u8>,
    pub alg: i64,
    pub sign_count: u32,
}

/// Where a ceremony happens.
#[derive(Debug, Clone)]
pub struct Party {
    /// The host name the passkeys are for (`moi.example.com`).
    pub id: String,
    /// The one origin moi's pages are served from (`https://moi.example.com`).
    pub origin: String,
}

const UP: u8 = 0x01;
const UV: u8 = 0x04;
const AT: u8 = 0x40;

fn client_data(raw: &[u8], kind: &str, challenge: &str, party: &Party) -> Result<(), String> {
    let data: Json = serde_json::from_slice(raw).map_err(|_| "the passkey's client data is not JSON")?;
    if data["type"] != kind {
        return Err(format!("not a {kind} ceremony"));
    }
    if data["challenge"].as_str() != Some(challenge) {
        return Err("the challenge is not the one moi gave".into());
    }
    if data["origin"].as_str() != Some(party.origin.as_str()) {
        return Err(format!("made on {} rather than on moi's page", data["origin"].as_str().unwrap_or("another page")));
    }
    if data["crossOrigin"] == true {
        return Err("made inside another page's frame".into());
    }
    Ok(())
}

struct AuthData<'a> {
    flags: u8,
    sign_count: u32,
    rest: &'a [u8],
}

fn auth_data<'a>(raw: &'a [u8], party: &Party) -> Result<AuthData<'a>, String> {
    if raw.len() < 37 {
        return Err("the authenticator data is too short".into());
    }
    if raw[..32] != Sha256::digest(party.id.as_bytes())[..] {
        return Err(format!("the passkey is not for {}", party.id));
    }
    let flags = raw[32];
    if flags & UP == 0 {
        return Err("nobody was present at the passkey".into());
    }
    if flags & UV == 0 {
        return Err("the passkey did not check who you are (Face ID, Touch ID or the passcode)".into());
    }
    let sign_count = u32::from_be_bytes([raw[33], raw[34], raw[35], raw[36]]);
    Ok(AuthData { flags, sign_count, rest: &raw[37..] })
}

/// Check the answer to a `navigator.credentials.create()` that moi asked with `challenge`: the new
/// passkey.
///
/// # Errors
/// What is wrong with it, in words.
pub fn register(answer: &Json, challenge: &str, party: &Party) -> Result<Credential, String> {
    let response = &answer["response"];
    let field = |name: &str| -> Result<Vec<u8>, String> {
        b64::decode(response[name].as_str().ok_or_else(|| format!("no {name}"))?)
    };
    client_data(&field("clientDataJSON")?, "webauthn.create", challenge, party)?;
    let (object, _) = cbor::decode(&field("attestationObject")?)?;
    let raw = object.text("authData").and_then(Value::as_bytes).ok_or("the attestation holds no authenticator data")?;
    let data = auth_data(raw, party)?;
    if data.flags & AT == 0 {
        return Err("the passkey sent no key".into());
    }
    let rest = data.rest;
    if rest.len() < 18 {
        return Err("the passkey's key is cut short".into());
    }
    let id_len = usize::from(u16::from_be_bytes([rest[16], rest[17]]));
    let id = rest.get(18..18 + id_len).ok_or("the passkey's id is cut short")?;
    let key_bytes = &rest[18 + id_len..];
    let (key, used) = cbor::decode(key_bytes)?;
    let alg = key.int(3).and_then(Value::as_int).ok_or("the key names no algorithm")?;
    let alg = i64::try_from(alg).map_err(|_| "an algorithm moi does not take")?;
    public_key(&key_bytes[..used], alg)?;
    let claimed = answer["id"].as_str().unwrap_or_default();
    if claimed != b64::url(id) {
        return Err("the passkey's id is not the one in its data".into());
    }
    Ok(Credential { id: b64::url(id), key: key_bytes[..used].to_vec(), alg, sign_count: data.sign_count })
}

/// The key of a COSE key, for ring: an uncompressed P-256 point, an Ed25519 key, or RSA's n and e.
fn public_key(cose: &[u8], alg: i64) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (key, _) = cbor::decode(cose)?;
    let bytes = |label: i128| key.int(label).and_then(Value::as_bytes).map(<[u8]>::to_vec);
    match (alg, key.int(1).and_then(Value::as_int)) {
        (ES256, Some(2)) => {
            let (x, y) = (bytes(-2).ok_or("no x")?, bytes(-3).ok_or("no y")?);
            if key.int(-1).and_then(Value::as_int) != Some(1) || x.len() != 32 || y.len() != 32 {
                return Err("an EC key that is not P-256".into());
            }
            Ok(([&[4u8][..], &x, &y].concat(), Vec::new()))
        }
        (EDDSA, Some(1)) => {
            let x = bytes(-2).ok_or("no x")?;
            if key.int(-1).and_then(Value::as_int) != Some(6) || x.len() != 32 {
                return Err("an OKP key that is not Ed25519".into());
            }
            Ok((x, Vec::new()))
        }
        (RS256, Some(3)) => Ok((bytes(-1).ok_or("no n")?, bytes(-2).ok_or("no e")?)),
        _ => Err(format!("algorithm {alg} is not one moi takes (ES256, EdDSA, RS256)")),
    }
}

/// What an assertion proved: whose passkey, and its new count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proved {
    pub id: String,
    pub sign_count: u32,
}

/// Check the answer to a `navigator.credentials.get()` that moi asked with `challenge`, against the
/// passkeys moi keeps.
///
/// # Errors
/// What is wrong with it, in words.
pub fn verify(answer: &Json, challenge: &str, party: &Party, known: &[Credential]) -> Result<Proved, String> {
    let id = answer["id"].as_str().ok_or("no passkey id")?;
    let credential = known.iter().find(|c| c.id == id).ok_or("a passkey moi does not know")?;
    let response = &answer["response"];
    let field = |name: &str| -> Result<Vec<u8>, String> {
        b64::decode(response[name].as_str().ok_or_else(|| format!("no {name}"))?)
    };
    let client = field("clientDataJSON")?;
    client_data(&client, "webauthn.get", challenge, party)?;
    let raw = field("authenticatorData")?;
    let data = auth_data(&raw, party)?;
    let signature = field("signature")?;
    let signed = [raw.as_slice(), &Sha256::digest(&client)].concat();
    let (key, exponent) = public_key(&credential.key, credential.alg)?;
    let ok = match credential.alg {
        ES256 => {
            signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, &key).verify(&signed, &signature)
        }
        EDDSA => signature::UnparsedPublicKey::new(&signature::ED25519, &key).verify(&signed, &signature),
        _ => signature::RsaPublicKeyComponents { n: &key, e: &exponent }.verify(
            &signature::RSA_PKCS1_2048_8192_SHA256,
            &signed,
            &signature,
        ),
    };
    ok.map_err(|_| "the passkey's signature does not match".to_string())?;
    // a count that goes back means a copy of the key: passkeys kept by Apple or Google count nothing
    if (credential.sign_count != 0 || data.sign_count != 0) && data.sign_count <= credential.sign_count {
        return Err("the passkey's count went back: it may have been copied".into());
    }
    Ok(Proved { id: credential.id.clone(), sign_count: data.sign_count })
}
