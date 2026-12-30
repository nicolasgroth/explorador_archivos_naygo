// Naygo — pruebas de la firma de paquetes.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;

/// Orden del grupo, en little-endian.
const L: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

fn check_rfc_8032(seed: &str, key: &str, message: &[u8], signature: &str) {
    let seed = from_hex(seed).unwrap();
    let key: PublicKey = from_hex(key).unwrap();
    let expected: Signature = from_hex(signature).unwrap();
    assert_eq!(public_key(&seed), Some(key));
    assert_eq!(sign(&seed, message), Some((key, expected)));
    assert!(verify(&key, message, &expected));
    assert!(!verify(&key, b"otro mensaje", &expected));
}

#[test]
fn rfc_8032_vector_1() {
    check_rfc_8032(
        "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
        b"",
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    );
}

#[test]
fn rfc_8032_vector_2() {
    check_rfc_8032(
        "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
        &[0x72],
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
    );
}

/// Con una clave de orden bajo, R = B y S = 1 calzaría con cualquier mensaje.
#[test]
fn weak_or_noncanonical_keys_verify_nothing() {
    let mut forged: Signature = [0; 64];
    forged[0] = 0x58;
    forged[1..32].fill(0x66);
    forged[32] = 1;
    for key in [
        "0100000000000000000000000000000000000000000000000000000000000000",
        "0100000000000000000000000000000000000000000000000000000000000080",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000080",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
        "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
    ] {
        let key = from_hex(key).unwrap();
        for message in [&b"uno"[..], b"dos", b"tres"] {
            assert!(!verify(&key, message, &forged), "{}", to_hex(&key));
        }
    }
}

#[test]
fn signature_has_a_single_valid_form() {
    let (key, signature) = sign(&[7; 32], b"mensaje").unwrap();
    let mut shifted = signature;
    let mut carry = 0;
    for (byte, order) in shifted[32..].iter_mut().zip(L) {
        let sum = *byte as u16 + order as u16 + carry;
        *byte = sum as u8;
        carry = sum >> 8;
    }
    assert!(verify(&key, b"mensaje", &signature));
    assert!(!verify(&key, b"mensaje", &shifted));

    let mut identity_r = signature;
    identity_r[..32].fill(0);
    identity_r[0] = 1;
    assert!(!verify(&key, b"mensaje", &identity_r));
}

#[test]
fn empty_seed_is_refused() {
    assert_eq!(public_key(&[0; 32]), None);
    assert_eq!(sign(&[0; 32], b""), None);
}

#[test]
fn only_listed_keys_are_isgroth() {
    assert_eq!(origin_among(&[1; 32], &[[2; 32], [1; 32]]), Origin::Isgroth);
    assert_eq!(origin_among(&[1; 32], &[[2; 32]]), Origin::External);
    assert_eq!(origin(&[1; 32]), Origin::External);
}

#[cfg(feature = "extensions-dev")]
#[test]
fn development_key_counts_as_isgroth() {
    let key = public_key(&dev_seed()).unwrap();
    assert_eq!(origin(&key), Origin::Isgroth);
    assert_eq!(origin_among(&key, ISGROTH_KEYS), Origin::External);
}

#[test]
fn blocks_by_id_and_version() {
    let version = |text| Version::parse(text).unwrap();
    let list = [
        Blocked {
            id: "cl.uno",
            up_to: Some(version("1.2.0")),
        },
        Blocked {
            id: "cl.dos",
            up_to: None,
        },
    ];
    assert!(is_blocked_among("cl.uno", &version("1.2.0"), &list));
    assert!(is_blocked_among("cl.uno", &version("0.9.9"), &list));
    assert!(!is_blocked_among("cl.uno", &version("1.2.1"), &list));
    assert!(is_blocked_among("cl.dos", &version("99.0.0"), &list));
    assert!(!is_blocked_among("cl.tres", &version("1.0.0"), &list));
    assert!(!is_blocked("cl.uno", &version("1.0.0")));
}

#[test]
fn hex_has_a_single_form() {
    assert_eq!(to_hex(&[0, 0xab, 0xff]), "00abff");
    assert_eq!(from_hex("00abff"), Some([0, 0xab, 0xff]));
    for text in [
        "00ABff", "00abf", "00abff00", "00abfg", "+0abff", "0ñbff", "",
    ] {
        assert_eq!(from_hex::<3>(text), None, "{text}");
    }
}
