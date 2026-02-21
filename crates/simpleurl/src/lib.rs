use serde::{Deserialize, Serialize};
use serde_with::{DeserializeFromStr, SerializeDisplay};
use std::fmt::Display;
use std::str::FromStr;
use winnow::Result;
use winnow::ascii::{dec_uint, hex_uint};
use winnow::combinator::{alt, fail, separated, trace};
use winnow::combinator::{eof, opt};
use winnow::combinator::{peek, seq};
use winnow::error::{ContextError, StrContext, StrContextValue};
use winnow::prelude::*;
use winnow::token::{rest, take_till, take_until};
use winnow::token::{take, take_while};
use winnow_parse_error::ParseError;

use generic::{GenericUrl, UrlHost, generic_url, url_host};
use non_generic::{NonGenericUrl, non_generic_url};
use relative::{RelativeUrl, relative_url};

pub mod generic;
pub mod non_generic;
pub mod relative;

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct UrlQuery {
    key: String,
    value: String,
}

impl UrlQuery {
    pub fn new(key: String, value: String) -> Self {
        Self { key, value }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn value(&self) -> &str {
        &self.value
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct UrlPath {
    path: Vec<String>,
    path_trailing_slash: bool,
    fragment: Option<String>,
    query: Option<Vec<UrlQuery>>,
}

impl UrlPath {
    pub fn new(
        path: Vec<String>,
        fragment: Option<String>,
        query: Option<Vec<UrlQuery>>,
        path_trailing_slash: bool,
    ) -> Self {
        Self {
            path,
            path_trailing_slash,
            fragment,
            query,
        }
    }

    fn is_valid(&self) -> bool {
        !(self.path.is_empty()
            && !self.path_trailing_slash
            && self.fragment.is_none()
            && self.query.is_none())
    }
}

impl UrlPath {
    pub fn path(&self) -> &[String] {
        &self.path
    }

    pub fn trailing_slash(&self) -> bool {
        self.path_trailing_slash
    }

    pub fn fragment(&self) -> Option<&String> {
        self.fragment.as_ref()
    }

    pub fn query(&self) -> Option<&Vec<UrlQuery>> {
        self.query.as_ref()
    }
}

impl Display for UrlPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = String::new();
        for part in self.path() {
            s.push('/');
            s.push_str(part);
        }

        if self.path_trailing_slash {
            s.push('/');
        }

        if let Some(query) = &self.query {
            if !query.is_empty() {
                s.push('?');
                let num_params = query.len();
                let last_index = num_params - 1;
                for (i, param) in query.iter().enumerate() {
                    s.push_str(&param.key);
                    s.push('=');
                    s.push_str(&param.value);
                    if i < last_index {
                        s.push('&');
                    }
                }
            }
        }

        if let Some(fragment) = &self.fragment() {
            s.push('#');
            s.push_str(&fragment);
        }

        write!(f, "{s}")
    }
}

pub(crate) fn word(s: &mut &str) -> Result<String> {
    // TODO: allow percent encoded versions of these chars
    take_while(1.., |c: char| {
        !matches!(
            c,
            '.' | '/'
                | ':'
                | '#'
                | '?'
                | '&'
                | '!'
                | '$'
                | '\''
                | '('
                | ')'
                | '*'
                | '+'
                | ','
                | ';'
                | '='
                | '@'
        )
    })
    .map(|s: &str| s.to_string())
    .parse_next(s)
}

/// Same as 'word' parser combinator, but allows '.'
fn almost_word(s: &mut &str) -> Result<String> {
    // TODO: allow percent encoded versions of these chars
    take_while(1.., |c: char| {
        !matches!(
            c,
            '/' | ':'
                | '#'
                | '?'
                | '&'
                | '!'
                | '$'
                | '\''
                | '('
                | ')'
                | '*'
                | '+'
                | ','
                | ';'
                | '='
                | '@'
        )
    })
    .map(|s: &str| s.to_string())
    .parse_next(s)
}

fn path(s: &mut &str) -> Result<Vec<String>> {
    let path = separated(1.., almost_word, "/").parse_next(s)?;
    Ok(path)
}

fn fragment(s: &mut &str) -> Result<String> {
    let _ = "#".parse_next(s)?;
    take_till(1.., |c: char| c == '?')
        .map(|s: &str| s.to_string())
        .parse_next(s)
}

fn url_query_param(s: &mut &str) -> Result<UrlQuery> {
    seq! {UrlQuery{
        key: take_until(1.., "=").map(|s: &str| s.to_string()),
        _: "=",
        value: alt((take_till(1.., |c: char| matches!(c, '#' | '&')), rest )).map(|s: &str| s.to_string()),
    }}
    .parse_next(s)
}

fn url_query(s: &mut &str) -> Result<Vec<UrlQuery>> {
    let _ = "?".parse_next(s)?;
    let query = separated(1.., url_query_param, "&").parse_next(s)?;
    let _ = opt(eof).parse_next(s)?;
    Ok(query)
}

fn slash(s: &mut &str) -> Result<bool> {
    let b = match opt("/").parse_next(s)? {
        Some(_) => true,
        None => false,
    };
    Ok(b)
}

fn url_path_helper(s: &mut &str) -> Result<UrlPath> {
    let first_slash = slash.parse_next(s)?;

    let path = match opt(path).parse_next(s)? {
        Some(path) => path,
        None => Vec::new(),
    };

    let path_trailing_slash = if slash.parse_next(s)? {
        true
    } else {
        if path.is_empty() { first_slash } else { false }
    };

    let query = opt(url_query).parse_next(s)?;
    let fragment = opt(fragment).parse_next(s)?;
    let _ = opt(eof).parse_next(s)?;
    Ok(UrlPath {
        path,
        path_trailing_slash,
        query,
        fragment,
    })
}

fn url_path(s: &mut &str) -> Result<UrlPath> {
    let (_, path) = url_path_helper.parse_peek(s)?;

    if !path.is_valid() {
        fail.parse_next(s)?;
    }

    url_path_helper.parse_next(s)
}

#[derive(Debug, DeserializeFromStr, SerializeDisplay, PartialEq, Eq)]
pub enum Url {
    Relative(RelativeUrl),
    Generic(GenericUrl),
    NonGeneric(NonGenericUrl),
}

fn url(s: &mut &str) -> Result<Url> {
    alt((
        // non_generic must come before generic
        non_generic_url.map(Url::NonGeneric),
        generic_url.map(Url::Generic),
        relative_url.map(Url::Relative),
    ))
    .parse_next(s)
}

impl FromStr for Url {
    type Err = ParseError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        url.parse(s).map_err(|e| ParseError::from_parse(e))
    }
}

impl Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Generic(url) => write!(f, "{url}"),
            Self::NonGeneric(url) => write!(f, "{url}"),
            Self::Relative(url) => write!(f, "{url}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::generic::{IP, IPV4, IPV6, UrlAuth, UrlAuthority, UrlDomain, UrlHost};

    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use s_string::s;

    #[rstest]
    #[case(
        "example.com",
        Url::Generic(GenericUrl::new(
            None,
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            None,
        ))
    )]
    #[case(
        "www.example.com",
        Url::Generic(GenericUrl::new(
            None,
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("www.example.com")), None))
            ),
            None
        ))
    )]
    #[case(
        "example.com/foo/bar",
        Url::Generic(GenericUrl::new(
            None,
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("example.com")) ,None))
            ),
            Some(UrlPath::new(vec![s!("foo"),s!("bar")], None, None, false))
        ))
    )]
    #[case(
        "www.example.com/foo/bar",
        Url::Generic(GenericUrl::new(
            None,
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("www.example.com")),None))
            ),
            Some(UrlPath::new(vec![s!("foo"),s!("bar")], None, None, false))
        ))
    )]
    #[case(
        "https://example.com",
        Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            None,
        ))
    )]
    #[case(
        "https://www.example.com",
        Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("www.example.com")),None))),
            None,
        ))
    )]
    #[case("http://example.com", Url::Generic(
       GenericUrl::new(
            Some(s!("http")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            None,
        )
    ))]
    #[case("https://example.com/", Url::Generic(        
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            Some(UrlPath::new(Vec::new(), None, None, true)),
        )))]
    #[case("https://example.com/foo/", Url::Generic(        
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            Some(UrlPath::new(vec![s!("foo")], None, None, true)),
        )))]
    #[case("https://www.example.com/path", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("www.example.com")),None))),
            Some(UrlPath::new(vec![s!("path")], None, None, false))
        )
    ))]
    #[case("https://example.com/path/to/page",
        Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            Some(UrlPath::new(vec![s!("path"), s!("to"), s!("page")], None, None, false))
        )
    ))]
    #[case("https://example.com/path/to/page?query=val", Url::Generic(        
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            Some(UrlPath::new(vec![s!("path"), s!("to"), s!("page")], None, Some(vec![UrlQuery::new(s!("query"), s!("val"))]), false))
        )))]
    #[case(
        "https://example.com/path/to/page?query=val&x=2#section",
        Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")),None))),
            Some(UrlPath::new(
                vec![s!("path"), s!("to"), s!("page")],
                Some(s!("section")),
                Some(vec![
                    UrlQuery::new(s!("query"), s!("val")),
                    UrlQuery::new(s!("x"), s!("2"))
                ])
                ,false
            ))
        ))
    )]
    // With Ports
    #[case("http://example.com:8080", Url::Generic(GenericUrl::new(
        Some(s!("http")),
        Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")), Some(8080)))),
        None
    )))]
    #[case("https://localhost:3000/", Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("localhost")), Some(3000)))),
            Some(UrlPath::new(Vec::new(), None, None, true))
    )))]
    #[case("ftp://example.com:21/resource.txt", Url::Generic(GenericUrl::new(
            Some(s!("ftp")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("example.com")), Some(21)))),
            Some(UrlPath::new(vec![s!("resource.txt")], None, None, false))
    )))]
    // Authentication // TODO: test complicated passwords
    #[case("https://user:pass@example.com", Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(Some(UrlAuth::new(s!("user"), Some(s!("pass")))), UrlHost::new(UrlDomain::Name(s!("example.com")), None))),
            None,
    )))]
    #[case("ftp://anonymous@ftp.example.com/resource.txt", Url::Generic(GenericUrl::new(
            Some(s!("ftp")),
            Some(UrlAuthority::new(Some(UrlAuth::new(s!("anonymous"), None)), UrlHost::new(UrlDomain::Name(s!("ftp.example.com")), None))),
            Some(UrlPath::new(vec![s!("resource.txt")], None, None, false))
    )))]
    // Everything
    #[case("https://user:pass@www.example.com:8080/path/to/thing.html?foo=bar&x=y#fragment",
        Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                Some(UrlAuth::new(s!("user"), Some(s!("pass")))),
                UrlHost::new(UrlDomain::Name(s!("www.example.com")), Some(8080))
            )),
            Some(UrlPath::new(
                vec![s!("path"),s!("to"), s!("thing.html")],
                Some(s!("fragment")),
                Some(vec![UrlQuery::new(s!("foo"), s!("bar")), UrlQuery::new(s!("x"), s!("y"))])
                ,false
            ))
        ))
    )]
    #[case("https://user:pass@127.0.0.1:8080/path/to/thing.html?foo=bar&x=y#fragment",
        Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                Some(UrlAuth::new(s!("user"), Some(s!("pass")))),
                UrlHost::new(UrlDomain::IP(IP::IPV4(IPV4::new(127, 0,0,1))), Some(8080))
            )),
            Some(UrlPath::new(
                vec![s!("path"),s!("to"), s!("thing.html")],
                Some(s!("fragment")),
                Some(vec![UrlQuery::new(s!("foo"), s!("bar")), UrlQuery::new(s!("x"), s!("y"))]), false
            ))
        ))
    )]
    #[case("https://user:pass@[::1]:8080/path/to/thing.html?foo=bar&x=y#fragment",
        Url::Generic(GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                Some(UrlAuth::new(s!("user"), Some(s!("pass")))),
                UrlHost::new(UrlDomain::IP(IP::IPV6(IPV6::new(0,0,0,0,0,0,0,1))), Some(8080))
            )),
            Some(UrlPath::new(
                vec![s!("path"),s!("to"), s!("thing.html")],
                Some(s!("fragment")),
                Some(vec![UrlQuery::new(s!("foo"), s!("bar")), UrlQuery::new(s!("x"), s!("y"))])
                ,false
            ))
        ))
    )]
    // IP Address
    #[case("http://127.0.0.1",
        Url::Generic(
GenericUrl::new(
           Some(s!("http")),
           Some(
               UrlAuthority::new(
                   None,
                    UrlHost::new(UrlDomain::IP(IP::IPV4(IPV4::new(127, 0,0, 1))),None)
               )
            ),
            None
        )
    ))]
    #[case("http://192.168.1.100:8080/", Url::Generic(
        GenericUrl::new(
           Some(s!("http")),
           Some(
               UrlAuthority::new(
                   None,
                    UrlHost::new(UrlDomain::IP(IP::IPV4(IPV4::new(192, 168,1,100))), Some(8080))
               )
            ),
Some(UrlPath::new(Vec::new(), None, None, true))        )
    ))]
    #[case("http://[2001:db8::1]:8080/", Url::Generic(   
        GenericUrl::new(
           Some(s!("http")),
           Some(
               UrlAuthority::new(
                   None,
                    UrlHost::new(UrlDomain::IP(IP::IPV6(IPV6::new(0x2001, 0xdb8, 0,0,0,0,0,1))), Some(8080))
               )
            ),
            Some(UrlPath::new(Vec::new(), None, None, true))
        )    ))]
    #[case("http://[::1]/", Url::Generic(
GenericUrl::new(
           Some(s!("http")),
           Some(
               UrlAuthority::new(
                   None,
                    UrlHost::new(UrlDomain::IP(IP::IPV6(IPV6::new(0,0,0,0,0,0,0,1))), None)
               )
            ),
Some(UrlPath::new(Vec::new(), None, None, true))        )    ))]
    #[case("http://[::]:8080", Url::Generic(
        GenericUrl::new(
           Some(s!("http")),
           Some(
               UrlAuthority::new(
                   None,
                    UrlHost::new(UrlDomain::IP(IP::IPV6(IPV6::new(0,0,0,0,0,0,0,0))), Some(8080))
               )
            ),
            None
        )    ))]
    // Fragments
    #[case("https://example.com/#top", Url::Generic( 
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("example.com")), None)
            )),
            Some(UrlPath::new(
                Vec::new(),
                Some(s!("top")),
                None, true
            ))
        )
    ))]
    #[case("https://example.com/path#section2", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("example.com")), None)
            )),
            Some(UrlPath::new(
                vec![s!("path")],
                Some(s!("section2")),
                None, false
            ))
        )))]
    // Query Only
    #[case("https://example.com?foo=bar", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("example.com")), None)
            )),
            Some(UrlPath::new(
                Vec::new(),
                None,
                Some(vec![UrlQuery::new(s!("foo"), s!("bar"))])
                ,false
            ))
        )
    ))]
    // Unusual Schemes
    #[case("mailto:user@example.com", Url::NonGeneric(
        NonGenericUrl::new(
            s!("mailto"),
            s!("user@example.com")
        )
    ))]
    #[case("tel:+123456789", Url::NonGeneric(
        NonGenericUrl::new(s!("tel"), s!("+123456789"))
    ))]
    #[case("file:///home/user/file.txt", Url::Generic(
        GenericUrl::new(
            Some(s!("file")),
            None,
            Some(UrlPath::new(vec![s!("home"), s!("user"), s!("file.txt")], None, None, false))
        )
    ))]
    #[case("data:text/plain;base64,SGVsbG8sIFdvcmxkIQ==", Url::NonGeneric(
        NonGenericUrl::new(s!("data"), s!("text/plain;base64,SGVsbG8sIFdvcmxkIQ=="))
    ))]
    // Relative and protocol-relative
    #[case("/relative/path", Url::Relative(
        RelativeUrl::new(UrlPath::new(vec![s!("relative"), s!("path")], None, None, false))
    ))]
    //#[case("//example.com/path", Url::Relative())] // TODO
    #[case("../up/one/level", Url::Relative(        
        RelativeUrl::new(UrlPath::new(vec![s!(".."), s!("up"), s!("one"), s!("level")], None, None, false)) // TODO
    ))]
    // Unicode/IDN
    #[case("https://xn--bcher-kva.example/", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("xn--bcher-kva.example")), None))),
            Some(UrlPath::new(Vec::new(), None, None, true)))
    ))]
    #[case("https://пример.рф/", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("пример.рф")), None))),
            Some(UrlPath::new(Vec::new(), None, None, true))
        )
    ))]
    #[case("https://例子.测试/", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(None, UrlHost::new(UrlDomain::Name(s!("例子.测试")), None))),
             Some(UrlPath::new(Vec::new(), None, None, true)))
    ))]
    // Weird but valid
    //#[case("http://example.com:80/path;;param?foo=bar", Url::Generic())] TODO? Probably don't want to support this
    #[case("https://example.com/some path/?q=a b", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("example.com")), None)
            )),
            Some(UrlPath::new(
                vec![s!("some path")],
                None,
                Some(vec![UrlQuery::new(s!("q"), s!("a b"))])
                ,true
            ))
        )
    ))]
    #[case("https://example.com/😃", Url::Generic(
        GenericUrl::new(
            Some(s!("https")),
            Some(UrlAuthority::new(
                None,
                UrlHost::new(UrlDomain::Name(s!("example.com")), None)
            )),
            Some(UrlPath::new(
                vec![s!("😃")],
                None,
                None, false
            ))
        )
    ))]
    fn test_url_fromstr_and_display_roundtrip(#[case] input: &str, #[case] expected: Url) {
        let parsed =
            Url::from_str(input).unwrap_or_else(|e| panic!("Failed to parse '{}': {e:?}", input));

        assert_eq!(parsed, expected);

        let printed = parsed.to_string();
        let reparsed = Url::from_str(&printed)
            .unwrap_or_else(|e| panic!("Failed to parse display output '{}': {e:?}", printed));
        assert_eq!(reparsed, expected, "Url values differ for '{}'", input);
        assert_eq!(
            reparsed.to_string(),
            printed,
            "Display outputs differ for '{}'",
            input
        );
    }

    #[test]
    fn test_make_relative() {
        let base = GenericUrl::from_str("https://example.com/asdf").unwrap();
        let relative = RelativeUrl::from_str("/foo/bar").unwrap();
        let expected = GenericUrl::from_str("https://example.com/foo/bar").unwrap();
        let actual = relative.relative_to(base);
        assert_eq!(actual, expected);
    }
}
