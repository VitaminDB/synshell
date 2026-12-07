use aes::cipher::{block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use anyhow::{anyhow, bail, Result};
use hkdf::Hkdf;
use num_bigint::BigUint;
use sha2::Sha256;
use zeroize::Zeroizing;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

const DH_PRIME_1024_BYTES: [u8; 128] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC9, 0x0F, 0xDA, 0xA2, 0x21, 0x68,
    0xC2, 0x34, 0xC4, 0xC6, 0x62, 0x8B, 0x80, 0xDC, 0x1C, 0xD1, 0x29, 0x02, 0x4E, 0x08,
    0x8A, 0x67, 0xCC, 0x74, 0x02, 0x0B, 0xBE, 0xA6, 0x3B, 0x13, 0x9B, 0x22, 0x51, 0x4A,
    0x08, 0x79, 0x8E, 0x34, 0x04, 0xDD, 0xEF, 0x95, 0x19, 0xB3, 0xCD, 0x3A, 0x43, 0x1B,
    0x30, 0x2B, 0x0A, 0x6D, 0xF2, 0x5F, 0x14, 0x37, 0x4F, 0xE1, 0x35, 0x6D, 0x6D, 0x51,
    0xC2, 0x45, 0xE4, 0x85, 0xB5, 0x76, 0x62, 0x5E, 0x7E, 0xC6, 0xF4, 0x4C, 0x42, 0xE9,
    0xA6, 0x37, 0xED, 0x6B, 0x0B, 0xFF, 0x5C, 0xB6, 0xF4, 0x06, 0xB7, 0xED, 0xEE, 0x38,
    0x6B, 0xFB, 0x5A, 0x89, 0x9F, 0xA5, 0xAE, 0x9F, 0x24, 0x11, 0x7C, 0x4B, 0x1F, 0xE6,
    0x49, 0x28, 0x66, 0x51, 0xEC, 0xE6, 0x53, 0x81, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF,
];

#[derive(Clone)]
pub enum SessionCipher {
    Plain,
    DhAes128(Zeroizing<[u8; 16]>),
}

fn to_fixed_128(n: &BigUint) -> [u8; 128] {
    let raw = n.to_bytes_be();
    let mut out = [0u8; 128];
    let len = raw.len().min(128);
    out[128 - len..].copy_from_slice(&raw[raw.len() - len..]);
    out
}

pub fn negotiate_dh(client_pub_bytes: &[u8]) -> Result<(SessionCipher, Vec<u8>)> {
    if client_pub_bytes.is_empty() || client_pub_bytes.len() > 128 {
        bail!("invalid DH public key length");
    }
    let prime = BigUint::from_bytes_be(&DH_PRIME_1024_BYTES);
    let generator = BigUint::from(2u32);
    let mut priv_bytes = Zeroizing::new([0u8; 128]);
    getrandom::getrandom(priv_bytes.as_mut()).map_err(|e| anyhow!("getrandom: {e}"))?;
    let priv_key = BigUint::from_bytes_be(priv_bytes.as_ref());
    let server_pub = generator.modpow(&priv_key, &prime);
    let client_pub = BigUint::from_bytes_be(client_pub_bytes);
    let shared_int = client_pub.modpow(&priv_key, &prime);
    let shared_bytes = Zeroizing::new(to_fixed_128(&shared_int));
    let hk = Hkdf::<Sha256>::new(None, shared_bytes.as_ref());
    let mut aes_key = Zeroizing::new([0u8; 16]);
    hk.expand(&[], aes_key.as_mut()).map_err(|_| anyhow!("hkdf expand failed"))?;
    Ok((SessionCipher::DhAes128(aes_key), to_fixed_128(&server_pub).to_vec()))
}

impl SessionCipher {
    pub fn encrypt(&self, plain: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        match self {
            SessionCipher::Plain => Ok((Vec::new(), plain.to_vec())),
            SessionCipher::DhAes128(key) => {
                let mut iv = [0u8; 16];
                getrandom::getrandom(&mut iv).map_err(|e| anyhow!("getrandom: {e}"))?;
                let ct = Aes128CbcEnc::new((&**key).into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(plain);
                Ok((iv.to_vec(), ct))
            }
        }
    }

    pub fn decrypt(&self, params: &[u8], value: &[u8]) -> Result<Vec<u8>> {
        match self {
            SessionCipher::Plain => Ok(value.to_vec()),
            SessionCipher::DhAes128(key) => {
                if params.len() != 16 {
                    bail!("invalid AES-CBC IV length");
                }
                let mut iv = [0u8; 16];
                iv.copy_from_slice(params);
                Aes128CbcDec::new((&**key).into(), &iv.into())
                    .decrypt_padded_vec::<Pkcs7>(value)
                    .map_err(|_| anyhow!("AES-CBC decrypt failed"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dh_roundtrip_matches_rfc2409() {
        let prime = BigUint::from_bytes_be(&DH_PRIME_1024_BYTES);
        let g = BigUint::from(2u32);
        let client_priv = BigUint::from(123456789u64);
        let client_pub = g.modpow(&client_priv, &prime);
        let (server_cipher, server_pub_bytes) = negotiate_dh(&to_fixed_128(&client_pub)).unwrap();
        let server_pub = BigUint::from_bytes_be(&server_pub_bytes);
        let shared = server_pub.modpow(&client_priv, &prime);
        let hk = Hkdf::<Sha256>::new(None, &to_fixed_128(&shared));
        let mut client_key = Zeroizing::new([0u8; 16]);
        hk.expand(&[], client_key.as_mut()).unwrap();
        let client_cipher = SessionCipher::DhAes128(client_key);

        let pem = b"-----BEGIN CERTIFICATE-----\nMIIB9zCC\n-----END CERTIFICATE-----\n";
        let (iv, ct) = server_cipher.encrypt(pem).unwrap();
        let dec = client_cipher.decrypt(&iv, &ct).unwrap();
        assert_eq!(dec, pem);
    }

    #[test]
    fn plain_roundtrip() {
        let (p, v) = SessionCipher::Plain.encrypt(b"hello").unwrap();
        assert!(p.is_empty());
        assert_eq!(SessionCipher::Plain.decrypt(&p, &v).unwrap(), b"hello");
    }
}
