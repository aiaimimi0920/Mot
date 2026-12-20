use super::RequestError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub(super) fn listen_address(raw: &str) -> Result<SocketAddr, String> {
    let address = raw
        .parse::<SocketAddr>()
        .map_err(|_| "invalid_voice_address")?;
    if address.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST)
        && address.ip() != IpAddr::V6(Ipv6Addr::LOCALHOST)
    {
        return Err("voice_requires_loopback".into());
    }
    Ok(address)
}

// Neither role nor the parsed request retains a copy of the incoming credential.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Role {
    Game,
    Admin,
}

pub(super) struct Access {
    game: String,
    admin: Option<String>,
    inject: bool,
}

fn valid(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn matches(token: &str, expected: &str) -> bool {
    token.len() == expected.len()
        && token
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

impl Access {
    pub(super) fn from_env() -> Result<Self, String> {
        let game = std::env::var("MOT_VOICE_TOKEN").map_err(|_| "missing MOT_VOICE_TOKEN")?;
        let admin = std::env::var_os("MOT_VOICE_ADMIN_TOKEN")
            .map(|s| s.into_string().map_err(|_| "invalid MOT_VOICE_ADMIN_TOKEN"))
            .transpose()?;
        let inject = std::env::var("MOT_VOICE_ALLOW_WAV_INJECTION").as_deref() == Ok("1");
        if inject
            && std::env::var_os("MOT_VOICE_DISABLE_HW_MIC").is_none()
            && std::env::var_os("MOT_VOICE_DISABLE_HW_AUDIO").is_none()
        {
            return Err("voice_injection_requires_disabled_hardware_mic".into());
        }
        Self::new(game, admin, inject)
    }

    pub(super) fn new(game: String, admin: Option<String>, inject: bool) -> Result<Self, String> {
        if !valid(&game) {
            return Err("MOT_VOICE_TOKEN must be 64 hex characters".into());
        }
        if admin
            .as_ref()
            .is_some_and(|s| !valid(s) || s.eq_ignore_ascii_case(&game))
            || (inject && admin.is_none())
        {
            return Err("MOT_VOICE_ADMIN_TOKEN must be a separate 64 hex credential".into());
        }
        Ok(Self {
            game,
            admin,
            inject,
        })
    }

    pub(super) fn authorize(
        &self,
        method: &str,
        target: &str,
        header: Option<&str>,
    ) -> Result<Role, RequestError> {
        let token = header
            .and_then(|h| h.strip_prefix("Bearer "))
            .ok_or((401, "voice_auth_required"))?;
        let path = target.split('?').next().unwrap_or_default();
        let admin = self.admin.as_ref().is_some_and(|s| matches(token, s));
        if !admin && !matches(token, &self.game) {
            return Err((401, "voice_auth_required"));
        }
        if path == "/voice/v1/inject_wav" && !self.inject {
            return Err((403, "voice_injection_disabled"));
        }
        if matches!(
            (method, path),
            ("GET", "/voice/v1/controller") | ("POST", "/voice/v1/controller/reset")
        ) {
            return if admin {
                Err((403, "voice_game_required"))
            } else {
                Ok(Role::Game)
            };
        }
        if admin {
            return Ok(Role::Admin);
        }
        match (method, path) {
            ("GET", "/health" | "/voice/v1/health" | "/voice/v1/status")
            | (
                "POST",
                "/voice/v1/mode"
                | "/voice/v1/ptt/start"
                | "/voice/v1/ptt/stop"
                | "/voice/v1/ptt/cancel"
                | "/voice/v1/barge_in"
                | "/voice/v1/tts/speak"
                | "/voice/v1/tts/stop",
            ) => Ok(Role::Game),
            _ => Err((403, "voice_admin_required")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::read_request;

    #[test]
    fn rejection_precedes_body_without_resetting_a_split_post() {
        use std::io::{Read, Write};
        use std::net::{Shutdown, TcpListener, TcpStream};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            super::super::serve_connection(
                stream,
                |_, _, _| Err((401, "voice_auth_required")),
                |_| panic!("unauthorized route"),
                |_| panic!("unexpected callback"),
            )
            .unwrap();
        });
        client
            .write_all(b"POST /voice/v1/mode HTTP/1.1\r\nContent-Length: 2\r\n\r\n")
            .unwrap();
        let mut first = [0; 12];
        client.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"HTTP/1.1 401");
        client.write_all(b"{}").unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.contains("voice_auth_required"));
        server.join().unwrap();
    }

    #[test]
    fn refuses_weak_shared_and_nonlocal_configuration() {
        let token = "ab".repeat(32);
        assert!(Access::new(String::new(), None, false).is_err());
        assert!(Access::new("x".repeat(64), None, false).is_err());
        assert!(Access::new(token.clone(), Some(token.to_uppercase()), false).is_err());
        assert!(Access::new(token, None, true).is_err());
        for bad in ["localhost:1", "0.0.0.0:19450", "[::]:1234", "192.0.2.1:80"] {
            assert!(listen_address(bad).is_err());
        }
        assert!(listen_address("[::1]:19450").is_ok());
        assert!(listen_address("127.0.0.1:0").is_ok());
    }

    #[test]
    fn checks_credentials_before_body_and_scopes_config_and_injection() {
        let game = "01".repeat(32);
        let admin = "02".repeat(32);
        let access = Access::new(game.clone(), Some(admin.clone()), false).unwrap();
        let status = "GET /voice/v1/status?since_seq=1 HTTP/1.1";
        let header = format!("Authorization: Bearer {game}\r\n");
        let parse = |s: &str| read_request(s.as_bytes(), |m, p, a| access.authorize(m, p, a));
        for (request, code) in [
            (format!("{status}\r\n\r\n"), 401),
            (
                format!("{status}\r\nAuthorization: Bearer wrong\r\n\r\n"),
                401,
            ),
            (format!("{status}\r\n{header}{header}\r\n"), 400),
            (format!("{status}\r\n{header}orIGin: null\r\n\r\n"), 403),
            (
                "POST /voice/v1/ptt/start HTTP/1.1\r\nContent-Length: 4096\r\n\r\n".into(),
                401,
            ),
            (
                format!("POST /voice/v1/config?x HTTP/1.1\r\n{header}\r\n"),
                403,
            ),
            (
                format!(
                    "POST /voice/v1/inject_wav HTTP/1.1\r\nAuthorization: Bearer {admin}\r\n\r\n"
                ),
                403,
            ),
        ] {
            assert_eq!(parse(&request).unwrap_err().0, code);
        }
        assert_eq!(
            parse(&format!("{status}\r\n{header}\r\n"))
                .unwrap()
                .unwrap()
                .role,
            Role::Game
        );
        let access = Access::new(game.clone(), Some(admin.clone()), true).unwrap();
        for target in ["/voice/v1/config", "/voice/v1/inject_wav"] {
            assert_eq!(
                access
                    .authorize("POST", target, Some(&format!("Bearer {game}")))
                    .unwrap_err()
                    .0,
                403
            );
            assert_eq!(
                access
                    .authorize("POST", target, Some(&format!("Bearer {admin}")))
                    .unwrap(),
                Role::Admin
            );
        }
    }
}
