// Naygo — firma Ed25519 de los paquetes y reconocimiento de su autor.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Único lugar que usa la biblioteca de firma, para poder cambiarla.

use super::manifest::Version;
#[cfg(feature = "extensions-dev")]
use std::sync::LazyLock;

pub type PublicKey = [u8; 32];
pub type Signature = [u8; 64];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Isgroth,
    External,
}

#[derive(Clone, Copy)]
struct Blocked {
    id: &'static str,
    /// Última versión bloqueada; `None` las bloquea todas.
    up_to: Option<Version>,
}

const ISGROTH_KEYS: &[PublicKey] = &[];
const BLOCKED: &[Blocked] = &[];

/// Derivarla cuesta, y `origin` también se llama al dibujar.
#[cfg(feature = "extensions-dev")]
static DEV_KEY: LazyLock<Option<PublicKey>> = LazyLock::new(|| public_key(&dev_seed()));

/// Clave pública de una semilla. `None` si la semilla es toda ceros.
pub fn public_key(seed: &[u8; 32]) -> Option<PublicKey> {
    key_pair(seed).map(|pair| *pair.pk)
}

pub fn sign(seed: &[u8; 32], message: &[u8]) -> Option<(PublicKey, Signature)> {
    let pair = key_pair(seed)?;
    Some((*pair.pk, *pair.sk.sign(message, None)))
}

/// Rechaza también claves y firmas con codificación no canónica o de orden bajo.
pub fn verify(key: &PublicKey, message: &[u8], signature: &Signature) -> bool {
    ed25519_compact::PublicKey::new(*key)
        .verify(message, &ed25519_compact::Signature::new(*signature))
        .is_ok()
}

fn key_pair(seed: &[u8; 32]) -> Option<ed25519_compact::KeyPair> {
    ed25519_compact::KeyPair::try_from_seed(ed25519_compact::Seed::new(*seed)).ok()
}

pub fn origin(key: &PublicKey) -> Origin {
    #[cfg(feature = "extensions-dev")]
    if DEV_KEY.as_ref() == Some(key) {
        return Origin::Isgroth;
    }
    origin_among(key, ISGROTH_KEYS)
}

fn origin_among(key: &PublicKey, isgroth: &[PublicKey]) -> Origin {
    if isgroth.contains(key) {
        Origin::Isgroth
    } else {
        Origin::External
    }
}

pub fn is_blocked(id: &str, version: &Version) -> bool {
    is_blocked_among(id, version, BLOCKED)
}

fn is_blocked_among(id: &str, version: &Version, list: &[Blocked]) -> bool {
    list.iter()
        .any(|entry| entry.id == id && entry.up_to.is_none_or(|last| *version <= last))
}

/// Semilla de la clave de desarrollo. Es pública: no protege nada y cualquiera puede firmar con ella.
#[cfg(feature = "extensions-dev")]
pub fn dev_seed() -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest("Naygo: clave publica de desarrollo de extensiones. No es secreta.").into()
}

pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// Solo minúsculas y el largo exacto, para que cada valor tenga una única escritura.
pub fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    let text = text.as_bytes();
    if text.len() != N * 2 {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(text.chunks_exact(2)) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests;
