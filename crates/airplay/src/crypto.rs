//! Encryption of the RAOP audio: a random AES-128 key is sent RSA-encrypted
//! (OAEP, SHA-1) to the speaker in the `ANNOUNCE`; every audio packet is
//! AES-128-CBC encrypted with the same IV, only whole 16-byte blocks (the
//! rest of the payload stays clear).

use aes::Aes128;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use rsa::{BigUint, Oaep, RsaPublicKey};
use sha1::Sha1;

/// The public key every RAOP receiver knows (modulus, base64) – published in
/// the RAOP protocol documentation. The exponent is 65537.
pub const RAOP_MODULUS_B64: &str = "59dE8qLieItsH1WgjrcFRKj6eUWqi+bGLOX1HL3U3GhC/j0Qg90u3sG/1CUtwC5vOYvfDmFI6oSFXi5ELabWJmT2dKHzBJKa3k9ok+8t9ucRqMd6DZHJ2YCCLlDRKSKv6kDqnw4UwPdpOMXziC/AMj3Z/lUVX1G7WSHCAWKf1zNS1eLvqr+boEjXuBOitnZ/bDzPHrTOZz0Dew0uowxf/+sG+NCK3eQJVxqcaJ/vEHKIVd2M+5qL71yJQ+87X6oV3eaYvt3zWZYD6z5vYTcrtij2VZ9Zmni/UAaHqn9JdsBWLUEpVviYnhimNVvYFZeCXg/IdTQ+x4IRdiXNv5hEew==";

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64; `pad` = with `=` (RAOP puts none into the SDP).
pub fn b64_encode(data: &[u8], pad: bool) -> String {
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= c.len() {
                s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else if pad {
                s.push('=');
            }
        }
    }
    s
}

/// Base64 decode (padding optional).
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        let v = B64.iter().position(|&x| x == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The key of the receivers.
pub fn raop_public_key() -> RsaPublicKey {
    let n = b64_decode(RAOP_MODULUS_B64).unwrap_or_default();
    #[allow(clippy::expect_used)]
    RsaPublicKey::new(BigUint::from_bytes_be(&n), BigUint::from(65_537u32))
        .expect("the built-in RAOP key is valid")
}

/// Key and IV of a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamKey {
    /// AES-128 key.
    pub key: [u8; 16],
    /// CBC initialisation vector.
    pub iv: [u8; 16],
}

impl StreamKey {
    /// Fresh random key and IV.
    pub fn random() -> Self {
        use rand::RngCore;
        let mut rng = rand::thread_rng();
        let mut k = Self {
            key: [0; 16],
            iv: [0; 16],
        };
        rng.fill_bytes(&mut k.key);
        rng.fill_bytes(&mut k.iv);
        k
    }

    /// The key, RSA-OAEP encrypted for `receiver`.
    pub fn encrypted_key(&self, receiver: &RsaPublicKey) -> Result<Vec<u8>, String> {
        receiver
            .encrypt(&mut rand::thread_rng(), Oaep::new::<Sha1>(), &self.key)
            .map_err(|e| e.to_string())
    }

    /// Encrypt a payload: whole blocks only, the tail stays as it is.
    pub fn encrypt(&self, payload: &mut [u8]) {
        let n = payload.len() / 16 * 16;
        if n == 0 {
            return;
        }
        let enc = cbc::Encryptor::<Aes128>::new((&self.key).into(), (&self.iv).into());
        let _ = enc.encrypt_padded_mut::<NoPadding>(&mut payload[..n], n);
    }

    /// Decrypt (receiver side / tests).
    pub fn decrypt(&self, payload: &mut [u8]) {
        let n = payload.len() / 16 * 16;
        if n == 0 {
            return;
        }
        let dec = cbc::Decryptor::<Aes128>::new((&self.key).into(), (&self.iv).into());
        let _ = dec.decrypt_padded_mut::<NoPadding>(&mut payload[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::RsaPrivateKey;

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(b64_encode(b"", true), "");
        assert_eq!(b64_encode(b"f", true), "Zg==");
        assert_eq!(b64_encode(b"fo", false), "Zm8");
        assert_eq!(b64_encode(b"foobar", true), "Zm9vYmFy");
        assert_eq!(b64_decode("Zm9vYmE").unwrap(), b"fooba");
        assert_eq!(b64_decode("Zm9vYg==").unwrap(), b"foob");
        assert!(b64_decode("a*b").is_none());
    }

    #[test]
    fn the_built_in_key_is_a_2048_bit_key() {
        let n = b64_decode(RAOP_MODULUS_B64).unwrap();
        assert_eq!(n.len(), 256, "2048 bits");
        assert_eq!(n[0] & 0x80, 0x80, "full length");
        assert_eq!(n[255] & 1, 1, "an RSA modulus is odd");
        let k = raop_public_key();
        let sk = StreamKey::random();
        assert_eq!(sk.encrypted_key(&k).unwrap().len(), 256);
    }

    #[test]
    fn aes_cbc_known_vector_and_partial_blocks() {
        // NIST SP 800-38A F.2.1, CBC-AES128.Encrypt, first block.
        let key = StreamKey {
            key: [
                0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
                0x4f, 0x3c,
            ],
            iv: [
                0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
                0x0e, 0x0f,
            ],
        };
        let mut block = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93,
            0x17, 0x2a,
        ];
        key.encrypt(&mut block);
        assert_eq!(
            block,
            [
                0x76, 0x49, 0xab, 0xac, 0x81, 0x19, 0xb2, 0x46, 0xce, 0xe9, 0x8e, 0x9b, 0x12, 0xe9,
                0x19, 0x7d
            ]
        );
        // 40 bytes: two blocks are encrypted, the last 8 bytes stay clear.
        let plain: Vec<u8> = (0..40).collect();
        let mut p = plain.clone();
        key.encrypt(&mut p);
        assert_ne!(p[..32], plain[..32]);
        assert_eq!(p[32..], plain[32..]);
        key.decrypt(&mut p);
        assert_eq!(p, plain);
    }

    #[test]
    fn the_key_travels_rsa_oaep() {
        let sk = RsaPrivateKey::new(&mut rand::thread_rng(), 1024).unwrap();
        let k = StreamKey::random();
        let enc = k.encrypted_key(&sk.to_public_key()).unwrap();
        let dec = sk.decrypt(Oaep::new::<Sha1>(), &enc).unwrap();
        assert_eq!(dec, k.key);
    }
}
