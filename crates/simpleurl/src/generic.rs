use crate::{UrlPath, url_path, word};

use serde::{Deserialize, Serialize};
use serde_with::{DeserializeFromStr, SerializeDisplay};
use std::fmt::Display;
use std::str::FromStr;
use winnow::Result;
use winnow::ascii::{dec_uint, hex_uint};
use winnow::combinator::{alt, fail, repeat_till, separated, trace};
use winnow::combinator::{eof, opt};
use winnow::combinator::{peek, seq};
use winnow::error::{ContextError, StrContext, StrContextValue};
use winnow::prelude::*;
use winnow::token::{rest, take_till, take_until};
use winnow::token::{take, take_while};
use winnow_parse_error::ParseError;

fn scheme(s: &mut &str) -> Result<String> {
    let scheme = take_until(1.., "://")
        .map(|s: &str| s.to_string())
        .parse_next(s)?;
    let _ = "://".parse_next(s)?;
    Ok(scheme)
}

fn username(s: &mut &str) -> Result<String> {
    take_till(1.., |c: char| matches!(c, ':' | '@'))
        .map(|s: &str| s.to_string())
        .parse_next(s)
}

fn password(s: &mut &str) -> Result<String> {
    let _ = ":".parse_next(s)?;
    take_until(1.., "@")
        .map(|s: &str| s.to_string())
        .parse_next(s)
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct IPV4(u8, u8, u8, u8);

impl IPV4 {
    pub fn new(a: u8, b: u8, c: u8, d: u8) -> Self {
        Self(a, b, c, d)
    }
}

impl Display for IPV4 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}.{}", self.0, self.1, self.2, self.3)
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct IPV6(u16, u16, u16, u16, u16, u16, u16, u16);

impl IPV6 {
    pub fn new(a: u16, b: u16, c: u16, d: u16, e: u16, f: u16, g: u16, h: u16) -> Self {
        Self(a, b, c, d, e, f, g, h)
    }

    pub fn zero() -> Self {
        Self(0, 0, 0, 0, 0, 0, 0, 0)
    }

    pub fn loopback() -> Self {
        Self(0, 0, 0, 0, 0, 0, 0, 1)
    }
}

impl Display for IPV6 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IPV6(0, 0, 0, 0, 0, 0, 0, 0) => {
                write!(f, "[::]")
            }
            IPV6(0, 0, 0, 0, 0, 0, 0, 1) => {
                write!(f, "[::1]")
            }
            _ => write!(
                f,
                "[{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}]",
                self.0, self.1, self.2, self.3, self.4, self.5, self.6, self.7,
            ),
        }
    }
}

#[derive(Debug, Eq, PartialEq, Clone)]
pub enum IP {
    IPV4(IPV4),
    IPV6(IPV6),
}

impl FromStr for IP {
    type Err = ParseError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        domain_ip.parse(s).map_err(|e| ParseError::from_parse(e))
    }
}

impl Display for IP {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::IPV4(ip) => write!(f, "{ip}"),
            Self::IPV6(ip) => write!(f, "{ip}"),
        }
    }
}

#[derive(Debug, Eq, PartialEq, Clone)]
pub enum UrlDomain {
    IP(IP),
    Name(String),
}

impl FromStr for UrlDomain {
    type Err = ParseError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        domain.parse(s).map_err(|e| ParseError::from_parse(e))
    }
}

fn parts(s: &mut &str) -> Result<Vec<String>> {
    let _ = ".".parse_next(s)?;
    separated(1.., word, ".").parse_next(s)
}

fn domain_name(s: &mut &str) -> Result<String> {
    let first = word.parse_next(s)?;
    let rest = opt(parts).parse_next(s)?;
    let domain_name = match rest {
        Some(mut parts) => {
            parts.insert(0, first);
            parts.join(".")
        }
        None => first,
    };

    Ok(domain_name)
}

fn u8(s: &mut &str) -> Result<u8> {
    dec_uint.parse_next(s)
}

fn u16_hex(s: &mut &str) -> Result<u16> {
    hex_uint.parse_next(s)
}

fn ipv4(s: &mut &str) -> Result<IPV4> {
    let parts: Vec<u8> = separated(4, u8, ".").parse_next(s)?;
    Ok(IPV4(parts[0], parts[1], parts[2], parts[3]))
}

#[derive(Debug, Eq, PartialEq)]
enum Hextet {
    U16(u16),
    Empty,
}

fn hextet(s: &mut &str) -> Result<Hextet> {
    let _ = opt(':').parse_next(s)?;

    let hextet = match opt(':').parse_next(s)? {
        Some(_) => Hextet::Empty,
        None => u16_hex.map(|n| Hextet::U16(n)).parse_next(s)?,
    };
    Ok(hextet)
}

fn ipv6_parts(s: &mut &str) -> Result<Vec<Hextet>> {
    repeat_till(1..9, hextet, "]")
        .map(|(addr, _)| addr)
        .parse_next(s)
}

fn ipv6(s: &mut &str) -> Result<IPV6> {
    let parts = ipv6_parts.parse_next(s)?;
    let len = parts.len();

    let mut addr = Vec::with_capacity(8);
    let mut empty_section_found = false;
    for part in &parts {
        match part {
            Hextet::U16(n) => {
                addr.push(*n);
            }
            Hextet::Empty => {
                if empty_section_found {
                    // Only one '::' allowed in a valid ipv6 addr
                    fail.parse_next(s)?;
                }
                empty_section_found = true;

                let needed = 8 - len;
                for _ in 0..=needed {
                    addr.push(0);
                }
            }
        }
    }

    while addr.len() < 8 {
        addr.insert(0, 0);
    }

    assert_eq!(addr.len(), 8);

    Ok(IPV6::new(
        addr[0], addr[1], addr[2], addr[3], addr[4], addr[5], addr[6], addr[7],
    ))
}

// TODO: support '%eth0' zone index on ipv6 addresses?

fn ipv6_domain(s: &mut &str) -> Result<IP> {
    let _ = "[".parse_next(s)?;
    let addr = ipv6.map(IP::IPV6).parse_next(s)?;
    // closing ']' is captured in the ipv6 combinator
    Ok(addr)
}

fn ipv4_domain(s: &mut &str) -> Result<IP> {
    ipv4.map(IP::IPV4).parse_next(s)
}

fn domain_ip(s: &mut &str) -> Result<IP> {
    alt((ipv4_domain, ipv6_domain)).parse_next(s)
}

impl Display for UrlDomain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::IP(s) => write!(f, "{s}"),
            Self::Name(name) => write!(f, "{name}"),
        }
    }
}

fn domain(s: &mut &str) -> Result<UrlDomain> {
    alt((
        domain_ip.map(UrlDomain::IP),
        domain_name.map(UrlDomain::Name),
    ))
    .parse_next(s)
}

fn port(s: &mut &str) -> Result<u32> {
    let _ = ":".parse_next(s)?;
    dec_uint.parse_next(s)
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct UrlHost {
    domain: UrlDomain,
    port: Option<u32>,
}

impl UrlHost {
    pub fn new(domain: UrlDomain, port: Option<u32>) -> Self {
        Self { domain, port }
    }

    pub fn domain(&self) -> &UrlDomain {
        &self.domain
    }

    pub fn port(&self) -> Option<u32> {
        self.port
    }
}

impl Display for UrlHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let port = match self.port {
            Some(port) => format!(":{}", port),
            None => String::new(),
        };
        write!(f, "{}{port}", self.domain)
    }
}

pub fn url_host(s: &mut &str) -> Result<UrlHost> {
    seq! {UrlHost{
        domain: domain,
        port: opt(port),
    }}
    .parse_next(s)
}

#[derive(Debug, Eq, PartialEq, Clone)]
pub struct UrlAuth {
    user: String,
    pass: Option<String>,
}

impl UrlAuth {
    pub fn new(user: String, pass: Option<String>) -> Self {
        Self { user, pass }
    }
}

impl Display for UrlAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = self.user.clone();
        if let Some(pass) = &self.pass {
            s.push(':');
            s.push_str(&pass);
        }
        s.push('@');
        write!(f, "{s}")
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct UrlAuthority {
    auth: Option<UrlAuth>,
    host: UrlHost,
}

impl UrlAuthority {
    pub fn new(auth: Option<UrlAuth>, host: UrlHost) -> Self {
        Self { auth, host }
    }

    pub fn auth(&self) -> Option<&UrlAuth> {
        self.auth.as_ref()
    }
}

impl UrlAuthority {
    pub fn host(&self) -> &UrlHost {
        &self.host
    }
}

impl Display for UrlAuthority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let auth = match &self.auth {
            Some(auth) => auth.to_string(),
            None => String::new(),
        };
        write!(f, "{auth}{}", self.host)
    }
}

fn auth(s: &mut &str) -> Result<UrlAuth> {
    seq! {UrlAuth{
        user: username,
        pass: opt(password),
        _: "@",
    }}
    .parse_next(s)
}

fn authority(s: &mut &str) -> Result<UrlAuthority> {
    seq! {UrlAuthority{
        auth: opt(auth),
        host: url_host,
    }}
    .parse_next(s)
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct GenericUrl {
    scheme: Option<String>,
    authority: Option<UrlAuthority>,
    path: Option<UrlPath>,
}

impl GenericUrl {
    pub fn new(
        scheme: Option<String>,
        authority: Option<UrlAuthority>,
        path: Option<UrlPath>,
    ) -> Self {
        Self {
            scheme,
            authority,
            path,
        }
    }

    pub fn scheme(&self) -> Option<&String> {
        self.scheme.as_ref()
    }

    pub fn authority(&self) -> Option<&UrlAuthority> {
        self.authority.as_ref()
    }

    pub fn path(&self) -> Option<&UrlPath> {
        self.path.as_ref()
    }
}

impl Display for GenericUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(scheme) = &self.scheme {
            write!(f, "{scheme}://")?;
        };

        if let Some(authority) = &self.authority {
            write!(f, "{authority}")?;
        };

        if let Some(path) = &self.path {
            write!(f, "{path}")?;
        };

        Ok(())
    }
}

impl FromStr for GenericUrl {
    type Err = ParseError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        generic_url.parse(s).map_err(ParseError::from_parse)
    }
}

pub fn generic_url(s: &mut &str) -> Result<GenericUrl> {
    {
        let scheme = peek(opt(scheme)).parse_next(s)?;
        let authority = peek(opt(authority)).parse_next(s)?;

        if scheme.is_none() && authority.is_none() {
            fail.parse_next(s)?;
        }

        if authority.is_some_and(|auth| auth.auth().is_some()) && scheme.is_none() {
            fail.parse_next(s)?;
        }
    }

    seq! {GenericUrl{
        scheme: opt(scheme),
        authority: opt(authority),
        path: opt(url_path),
    }}
    .parse_next(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use s_string::s;

    #[test]
    fn test_domain() {
        let mut input = "localhost";
        let expected = Ok(UrlDomain::Name(s!("localhost")));
        let actual = domain.parse_next(&mut input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_authority() {
        let mut input = "localhost";
        let expected = Ok(UrlAuthority {
            auth: None,
            host: UrlHost {
                domain: UrlDomain::Name(String::from("localhost")),
                port: None,
            },
        });
        let actual = authority.parse_next(&mut input);
        assert_eq!(actual, expected);
        assert!(input.is_empty());
    }

    #[test]
    fn test_authority_with_port() {
        let mut input = "localhost:3000";
        let expected = Ok(UrlAuthority {
            auth: None,
            host: UrlHost {
                domain: UrlDomain::Name(String::from("localhost")),
                port: Some(3000),
            },
        });
        let actual = authority.parse_next(&mut input);
        assert_eq!(actual, expected);
        assert!(input.is_empty());
    }

    #[test]
    fn test_authority_with_port_and_leftover() {
        let mut input = "localhost:3000/";
        let expected = Ok(UrlAuthority {
            auth: None,
            host: UrlHost {
                domain: UrlDomain::Name(String::from("localhost")),
                port: Some(3000),
            },
        });
        let actual = authority.parse_next(&mut input);
        assert_eq!(actual, expected);

        assert_eq!(input, "/");
    }

    #[test]
    fn test_generic_parts() {
        let mut input = "https://localhost";

        let expected = Ok(s!("https"));
        let actual = scheme.parse_next(&mut input);
        assert_eq!(actual, expected);

        let expected = Ok(UrlAuthority {
            auth: None,
            host: UrlHost {
                domain: UrlDomain::Name(s!("localhost")),
                port: None,
            },
        });
        let actual = authority.parse_next(&mut input);
        assert_eq!(actual, expected);

        assert!(input.is_empty());
    }

    #[test]
    fn test_generic() {
        let input = "https://localhost";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("localhost")),
                    port: None,
                },
            }),
            path: None,
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_with_path() {
        let input = "https://localhost/path";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("localhost")),
                    port: None,
                },
            }),
            path: Some(UrlPath {
                path: vec![s!("path")],
                path_trailing_slash: false,
                fragment: None,
                query: None,
            }),
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_with_two_domain_parts() {
        let input = "https://example.com";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("example.com")),
                    port: None,
                },
            }),
            path: None,
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_with_domain_parts_and_trailing_slash() {
        let input = "https://example.com/";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("example.com")),
                    port: None,
                },
            }),
            path: Some(UrlPath {
                path: Vec::new(),
                path_trailing_slash: true,
                fragment: None,
                query: None,
            }),
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_with_multiple_domain_parts() {
        let input = "https://www.example.com";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("www.example.com")),
                    port: None,
                },
            }),
            path: None,
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_trailing_slash() {
        let input = "https://localhost/";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("localhost")),
                    port: None,
                },
            }),
            path: Some(UrlPath {
                path: Vec::new(),
                path_trailing_slash: true,
                fragment: None,
                query: None,
            }),
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_port() {
        let input = "https://localhost:3000";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("localhost")),
                    port: Some(3000),
                },
            }),
            path: None,
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_port_trailing_slash() {
        let input = "https://localhost:3000/";
        let expected = Ok(GenericUrl {
            scheme: Some(s!("https")),
            authority: Some(UrlAuthority {
                auth: None,
                host: UrlHost {
                    domain: UrlDomain::Name(s!("localhost")),
                    port: Some(3000),
                },
            }),
            path: Some(UrlPath {
                path: Vec::new(),
                path_trailing_slash: true,
                fragment: None,
                query: None,
            }),
        });
        let actual = GenericUrl::from_str(&input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_ipv6_domain_zero() {
        let input = "[::]";
        let expected = Ok(IP::IPV6(IPV6::new(0, 0, 0, 0, 0, 0, 0, 0)));
        let actual = IP::from_str(input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_ipv6_domain() {
        let input = "[2001:db8::1]";
        let expected = Ok(IP::IPV6(IPV6::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)));
        let actual = IP::from_str(input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_ipv6_not_domain_name() {
        let input = "[::1]";
        let expected = Ok(UrlDomain::IP(IP::IPV6(IPV6::new(0, 0, 0, 0, 0, 0, 0, 1))));
        let actual = UrlDomain::from_str(input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_generic_scheme_no_authority() {
        let input = "file:///home/agaia/Desktop";
        let expected = Ok(GenericUrl {
            scheme: Some(String::from("file")),
            authority: None,
            path: Some(UrlPath {
                path: vec![
                    String::from("home"),
                    String::from("agaia"),
                    String::from("Desktop"),
                ],
                fragment: None,
                query: None,
                path_trailing_slash: false,
            }),
        });
        let actual = GenericUrl::from_str(input);
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_doesnt_parse_non_generic_long() {
        let input = "data:text/plain;base64,SGVsbG8sIFdvcmxkIQ==";
        let res = GenericUrl::from_str(input);
        assert!(res.is_err(), "Expected error, got\n{res:?}");
    }

    #[test]
    fn test_doesnt_parse_non_generic_short() {
        let input = "tel:+123456789";
        let res = GenericUrl::from_str(input);
        assert!(res.is_err(), "Expected error, got\n{res:?}");
    }

    #[test]
    fn test_doesnt_parse_non_generic_with_at_sign() {
        let input = "mailto:foo@bar.com";
        let res = GenericUrl::from_str(input);
        assert!(res.is_err(), "Expected error, got\n{res:?}");
    }
}
