//! The App's private key and the JWTs it signs.

use std::fmt;

use ganzir_config::Secret;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::Serialize;

#[cfg(any(test, feature = "test-stub"))]
pub(crate) const TEST_PEM: &str = include_str!("../tests/fixtures/test-only-app-key.pem");

/// How far in the past a JWT's `iat` is set, in seconds: GitHub refuses an
/// `iat` in its future, so this absorbs a local clock that is fast.
pub const JWT_BACKDATE_SECS: u64 = 60;

/// How long after now a JWT expires, in seconds: 9 minutes, under GitHub's
/// 10-minute limit, leaving a margin for a local clock that is slow.
pub const JWT_LIFETIME_SECS: u64 = 9 * 60;

/// The App's private key, parsed once from its PEM.
///
/// Debug formatting redacts the key, and the key type does not implement serialization.
///
/// ```compile_fail
/// fn assert_serializable<T: serde::Serialize>() {}
/// assert_serializable::<ganzir_github_app::AppKey>();
/// ```
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub struct AppKey(EncodingKey);

impl AppKey {
    /// Loads the bundled RSA fixture for signing JWTs against a stub.
    ///
    /// # Errors
    ///
    /// Returns [`KeyError`] if the fixture fails to parse.
    #[cfg(any(test, feature = "test-stub"))]
    pub fn for_tests() -> Result<Self, KeyError> {
        Self::from_pem(Secret::new(TEST_PEM.to_owned()))
    }

    /// Parses `pem`, the App's RSA private key, and drops the `Secret`.
    ///
    /// # Errors
    ///
    /// [`KeyError`] when `pem` is not an RSA PEM. It never quotes the key.
    pub fn from_pem(pem: Secret<String>) -> Result<Self, KeyError> {
        let parsed = EncodingKey::from_rsa_pem(pem.expose_secret().trim().as_bytes());
        drop(pem);
        parsed.map(AppKey).map_err(|_| KeyError)
    }

    /// A JWT for App `app_id` at `now`, in seconds since the Unix epoch:
    /// RS256, `iat = now − 60`, `exp = now + 540`, `iss` = `app_id`.
    ///
    /// # Errors
    ///
    /// One fixed sentence if signing fails. It never holds the key.
    pub fn jwt(&self, app_id: u64, now: u64) -> Result<Jwt, String> {
        let claims = Claims::at(app_id, now);
        jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims, &self.0)
            .map(Jwt)
            .map_err(|_| "could not sign the App's JWT".into())
    }
}

impl fmt::Debug for AppKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AppKey(<redacted>)")
    }
}

/// The App's private key did not parse as an RSA PEM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyError;

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the App's private key is not an RSA PEM")
    }
}

impl std::error::Error for KeyError {}

/// A JWT's claims.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Claims {
    pub(crate) iat: u64,
    pub(crate) exp: u64,
    pub(crate) iss: String,
}

impl Claims {
    pub(crate) fn at(app_id: u64, now: u64) -> Self {
        Self {
            iat: now.saturating_sub(JWT_BACKDATE_SECS),
            exp: now.saturating_add(JWT_LIFETIME_SECS),
            iss: app_id.to_string(),
        }
    }
}

/// A signed bearer credential for one App-authenticated request.
///
/// Debug and display formatting redact the JWT. Use [`Self::expose`] to send a
/// request of your own as the App. [`AppAuth`](crate::AppAuth) signs and sends
/// its own.
///
/// The JWT type does not implement serialization.
///
/// ```compile_fail
/// fn assert_serializable<T: serde::Serialize>() {}
/// assert_serializable::<ganzir_github_app::Jwt>();
/// ```
// design-basis:ganzir-github-app/credentials-stay-out-of-output
pub struct Jwt(String);

impl Jwt {
    /// The JWT itself, only for sending one request with it as the bearer.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Jwt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Jwt(<redacted>)")
    }
}

impl fmt::Display for Jwt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use jsonwebtoken::{DecodingKey, Validation, decode, decode_header};
    use serde::Deserialize;

    use super::*;

    pub(crate) use super::TEST_PEM;
    const TEST_PUBLIC_PEM: &str = include_str!("../tests/fixtures/test-only-app-key.pub.pem");

    pub(crate) fn test_key() -> AppKey {
        AppKey::for_tests().unwrap_or_else(|e| unreachable!("{e}"))
    }

    #[derive(Debug, Deserialize)]
    struct Decoded {
        iat: u64,
        exp: u64,
        iss: String,
    }

    #[test]
    fn the_jwt_is_rs256_with_backdated_iat_and_a_nine_minute_exp() {
        let now = 1_800_000_000;
        let jwt = test_key().jwt(123_456, now).expect("signed");
        let header = decode_header(jwt.expose()).expect("a JWT header");
        assert_eq!(header.alg, Algorithm::RS256);
        let key = DecodingKey::from_rsa_pem(TEST_PUBLIC_PEM.as_bytes()).expect("public key");
        let mut validation = Validation::new(Algorithm::RS256);
        // The injected clock is not the real one.
        validation.validate_exp = false;
        validation.set_required_spec_claims(&["exp", "iat", "iss"]);
        validation.set_issuer(&["123456"]);
        let claims = decode::<Decoded>(jwt.expose(), &key, &validation)
            .expect("verifies with the public half")
            .claims;
        assert_eq!(claims.iat, now - 60);
        assert_eq!(claims.exp, now + 540);
        assert_eq!(claims.iss, "123456");
    }

    #[test]
    fn a_pem_that_does_not_parse_is_refused_without_quoting_it() {
        for bad in [
            "not a key",
            "",
            "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----",
        ] {
            let error = AppKey::from_pem(Secret::new(bad.to_owned())).expect_err(bad);
            assert_eq!(error.to_string(), "the App's private key is not an RSA PEM");
        }
    }

    #[test]
    fn a_signing_failure_gives_a_fixed_message() {
        // An HMAC secret cannot sign with RS256.
        let key = AppKey(EncodingKey::from_secret(b"not an RSA key"));
        assert_eq!(
            key.jwt(1, 1_800_000_000).map(|_| ()),
            Err("could not sign the App's JWT".into())
        );
    }

    #[test]
    fn neither_the_key_nor_a_jwt_prints() {
        let key = test_key();
        assert_eq!(format!("{key:?}"), "AppKey(<redacted>)");
        let jwt = key.jwt(1, 1_800_000_000).expect("signed");
        let secret = jwt.expose().to_owned();
        for shown in [format!("{jwt:?}"), jwt.to_string()] {
            assert!(!shown.contains(&secret), "{shown}");
            assert!(!shown.contains("eyJ"), "{shown}");
        }
        let body: String = TEST_PEM.lines().nth(1).unwrap_or_default().into();
        assert!(!format!("{key:?}").contains(&body));
    }
}
