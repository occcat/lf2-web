//! The cryptography of the connections, in Rust alone.
//!
//! `str0m` has an optional part that does the same. That one makes its certificates with a crate
//! that builds a C library, for which every computer that builds this would need more than Rust.

use std::sync::Arc;
use std::time::Instant;

use hmac::{Hmac, KeyInit, Mac};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::EncodePrivateKey;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use str0m::crypto::dtls::{
    DtlsCert, DtlsImplError, DtlsInstance, DtlsOutput, DtlsProvider, DtlsVersion, ProtocolVersion,
};
use str0m::crypto::{
    AeadAes128GcmCipher, AeadAes256GcmCipher, Aes128CmSha1_80Cipher, CryptoError, CryptoProvider,
    Sha1HmacProvider, Sha1Provider, Sha256Provider, SrtpProvider, SupportedAeadAes128Gcm,
    SupportedAeadAes256Gcm, SupportedAes128CmSha1_80,
};

pub fn provider() -> CryptoProvider {
    CryptoProvider {
        srtp_provider: &NoMedia,
        sha1_hmac_provider: &Hashes,
        sha1_provider: &Hashes,
        sha256_provider: &Hashes,
        dtls_provider: &Dtls,
    }
}

#[derive(Debug)]
struct Hashes;

impl Sha1HmacProvider for Hashes {
    fn sha1_hmac(&self, key: &[u8], payloads: &[&[u8]]) -> [u8; 20] {
        let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(key) else {
            return [0; 20]; // It takes keys of any length.
        };
        payloads.iter().for_each(|payload| mac.update(payload));
        mac.finalize().into_bytes().into()
    }
}

impl Sha1Provider for Hashes {
    fn sha1(&self, data: &[u8]) -> [u8; 20] {
        Sha1::digest(data).into()
    }
}

impl Sha256Provider for Hashes {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        Sha256::digest(data).into()
    }
}

#[derive(Debug)]
struct Dtls;

impl DtlsProvider for Dtls {
    fn generate_certificate(&self) -> Option<DtlsCert> {
        certificate()
    }

    fn new_dtls(
        &self,
        cert: &DtlsCert,
        now: Instant,
        version: DtlsVersion,
        mtu: Option<usize>,
    ) -> Result<Box<dyn DtlsInstance>, CryptoError> {
        // The other side has shown already that it is where it says.
        let mut config = dimpl::Config::builder().use_server_cookie(false);
        if let Some(mtu) = mtu {
            config = config.mtu(mtu);
        }
        let config = Arc::new(config.build().map_err(CryptoError::DtlsImpl)?);
        let cert = cert.clone();
        Ok(Box::new(Session(match version {
            DtlsVersion::Dtls12 => dimpl::Dtls::new_12(config, cert, now),
            DtlsVersion::Dtls13 => dimpl::Dtls::new_13(config, cert, now),
            _ => dimpl::Dtls::new_auto(config, cert, now),
        })))
    }
}

struct Session(dimpl::Dtls);

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session")
    }
}

impl DtlsInstance for Session {
    fn set_active(&mut self, active: bool) {
        self.0.set_active(active);
    }

    fn handle_packet(&mut self, packet: &[u8]) -> Result<(), DtlsImplError> {
        self.0.handle_packet(packet)
    }

    fn poll_output<'a>(&mut self, buf: &'a mut [u8]) -> DtlsOutput<'a> {
        self.0.poll_output(buf)
    }

    fn handle_timeout(&mut self, now: Instant) -> Result<(), DtlsImplError> {
        self.0.handle_timeout(now)
    }

    fn send_application_data(&mut self, data: &[u8]) -> Result<usize, DtlsImplError> {
        self.0.send_application_data(data)
    }

    fn is_active(&self) -> bool {
        self.0.is_active()
    }

    fn protocol_version(&self) -> Option<ProtocolVersion> {
        self.0.protocol_version()
    }

    fn is_closing(&self) -> bool {
        self.0.is_closing()
    }

    fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    fn close(&mut self) -> Result<(), DtlsImplError> {
        self.0.close()
    }
}

/// A new key with a certificate. Nobody reads more in it than the key, because each side has told
/// the other the hash of its certificate. So it says nothing about the player or the computer.
fn certificate() -> Option<DtlsCert> {
    /// ecdsa-with-SHA256
    const SIGNED_WITH: &[u8] = &[0x30, 10, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2];
    /// id-ecPublicKey on the curve prime256v1
    const KEY_OF: &[u8] = &[
        0x30, 19, 6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3,
        1, 7,
    ];
    const SEQUENCE: u8 = 0x30;
    const SET: u8 = 0x31;
    const INTEGER: u8 = 2;
    const BITS: u8 = 3;
    const UTF8: u8 = 12;
    const UTC_TIME: u8 = 23;
    const COMMON_NAME: &[u8] = &[6, 3, 0x55, 4, 3];

    let key = SigningKey::try_generate().ok()?;
    let point = key.verifying_key().to_sec1_point(false);
    // Firefox wants it to be another one each time. It is positive, and has no zeros in front.
    let mut serial: [u8; 16] = Sha256::digest(point)[..16].try_into().ok()?;
    serial[0] = serial[0] & 0x7f | 0x40;

    let name = [COMMON_NAME, &der(UTF8, &[b"WebRTC"])].concat();
    let name = der(SEQUENCE, &[&der(SET, &[&der(SEQUENCE, &[&name])])]);
    let always = [
        der(UTC_TIME, &[b"700101000000Z"]),
        der(UTC_TIME, &[b"491231235959Z"]),
    ];
    let content = der(
        SEQUENCE,
        &[
            &der(0xa0, &[&der(INTEGER, &[&[2]])]), // The third version
            &der(INTEGER, &[&serial]),
            SIGNED_WITH,
            &name,
            &der(SEQUENCE, &[&always.concat()]),
            &name,
            &der(SEQUENCE, &[KEY_OF, &der(BITS, &[&[0], point.as_bytes()])]),
        ],
    );
    let signature: DerSignature = key.sign(&content);
    let signature = der(BITS, &[&[0], signature.as_bytes()]);
    Some(DtlsCert {
        certificate: der(SEQUENCE, &[&content, SIGNED_WITH, &signature]),
        private_key: key.to_pkcs8_der().ok()?.as_bytes().to_vec(),
    })
}

/// A piece of DER of fewer than 64 KiB.
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    let mut piece = vec![tag];
    match content.len() {
        length @ ..0x80 => piece.push(length as u8),
        length @ ..0x100 => piece.extend([0x81, length as u8]),
        length => {
            piece.push(0x82);
            piece.extend((length as u16).to_be_bytes());
        }
    }
    piece.extend(content);
    piece
}

/// There is no sound or picture to encrypt. The two sides still agree on keys for them.
#[derive(Debug)]
struct NoMedia;

fn no_media<T>() -> Result<T, CryptoError> {
    Err(CryptoError::Other("no media".into()))
}

impl SrtpProvider for NoMedia {
    fn aes_128_cm_sha1_80(&self) -> &'static dyn SupportedAes128CmSha1_80 {
        &NoMedia
    }

    fn aead_aes_128_gcm(&self) -> &'static dyn SupportedAeadAes128Gcm {
        &NoMedia
    }

    fn aead_aes_256_gcm(&self) -> &'static dyn SupportedAeadAes256Gcm {
        &NoMedia
    }

    fn srtp_aes_128_ecb_round(&self, _: &[u8], _: &[u8], _: &mut [u8]) {}

    fn srtp_aes_256_ecb_round(&self, _: &[u8], _: &[u8], _: &mut [u8]) {}
}

impl SupportedAes128CmSha1_80 for NoMedia {
    fn create_cipher(&self, _: [u8; 16], _: bool) -> Box<dyn Aes128CmSha1_80Cipher> {
        Box::new(NoMedia)
    }
}

impl SupportedAeadAes128Gcm for NoMedia {
    fn create_cipher(&self, _: [u8; 16], _: bool) -> Box<dyn AeadAes128GcmCipher> {
        Box::new(NoMedia)
    }
}

impl SupportedAeadAes256Gcm for NoMedia {
    fn create_cipher(&self, _: [u8; 32], _: bool) -> Box<dyn AeadAes256GcmCipher> {
        Box::new(NoMedia)
    }
}

impl Aes128CmSha1_80Cipher for NoMedia {
    fn encrypt(&mut self, _: &[u8; 16], _: &[u8], _: &mut [u8]) -> Result<(), CryptoError> {
        no_media()
    }

    fn decrypt(&mut self, _: &[u8; 16], _: &[u8], _: &mut [u8]) -> Result<(), CryptoError> {
        no_media()
    }
}

impl AeadAes128GcmCipher for NoMedia {
    fn encrypt(
        &mut self,
        _: &[u8; 12],
        _: &[u8],
        _: &[u8],
        _: &mut [u8],
    ) -> Result<(), CryptoError> {
        no_media()
    }

    fn decrypt(
        &mut self,
        _: &[u8; 12],
        _: &[&[u8]],
        _: &[u8],
        _: &mut [u8],
    ) -> Result<usize, CryptoError> {
        no_media()
    }
}

impl AeadAes256GcmCipher for NoMedia {
    fn encrypt(
        &mut self,
        _: &[u8; 12],
        _: &[u8],
        _: &[u8],
        _: &mut [u8],
    ) -> Result<(), CryptoError> {
        no_media()
    }

    fn decrypt(
        &mut self,
        _: &[u8; 12],
        _: &[&[u8]],
        _: &[u8],
        _: &mut [u8],
    ) -> Result<usize, CryptoError> {
        no_media()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_is_new_each_time_and_has_the_right_form() {
        let (one, other) = (certificate().unwrap(), certificate().unwrap());
        assert_ne!(one.certificate, other.certificate);
        assert_ne!(one.private_key, other.private_key);
        for cert in [&one.certificate, &other.certificate] {
            // The outermost length is that of everything behind it.
            let (head, rest) = cert.split_at(4);
            assert_eq!(head[..2], [0x30, 0x82]);
            let length = u16::from_be_bytes([head[2], head[3]]);
            assert_eq!(usize::from(length), rest.len());
        }
    }

    #[test]
    fn lengths_are_written_in_the_shortest_way() {
        assert_eq!(der(4, &[&[7; 2]]), [4, 2, 7, 7]);
        assert_eq!(der(4, &[&[7; 127]])[..3], [4, 127, 7]);
        assert_eq!(der(4, &[&[7; 128]])[..4], [4, 0x81, 128, 7]);
        assert_eq!(der(4, &[&[7; 200], &[7; 56]])[..5], [4, 0x82, 1, 0, 7]);
    }
}
