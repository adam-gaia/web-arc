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

fn custom_scheme(s: &mut &str) -> Result<String> {
    let scheme = take_until(1.., ":")
        .map(|s: &str| s.to_string())
        .parse_next(s)?;

    if peek::<&str, &str, ContextError, &str>("//")
        .parse_next(s)
        .is_ok()
    {
        fail.parse_next(s)?;
    }

    let _ = ":".parse_next(s)?;
    Ok(scheme)
}

#[derive(Debug, PartialEq, Eq)]
pub struct NonGenericUrl {
    scheme: String,
    path: String,
}

impl NonGenericUrl {
    pub fn new(scheme: String, path: String) -> Self {
        Self { scheme, path }
    }
}

impl Display for NonGenericUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.scheme, self.path)
    }
}

impl FromStr for NonGenericUrl {
    type Err = ParseError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        non_generic_url.parse(s).map_err(ParseError::from_parse)
    }
}

pub fn non_generic_url(s: &mut &str) -> Result<NonGenericUrl> {
    let scheme = custom_scheme.parse_next(s)?;

    if let Some(_) = opt(peek("//")).parse_next(s)? {
        // Its actually a generic url
        fail.parse_next(s)?;
    }

    let path = rest.map(|s: &str| s.to_string()).parse_next(s)?;

    Ok(NonGenericUrl { scheme, path })
}

#[cfg(test)]
mod tests {
    use crate::Url;

    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn test_error_on_generic() {
        let input = "https://example.com";
        let res = NonGenericUrl::from_str(input);
        assert!(
            res.is_err(),
            "NonGenericUrl shouldnt be able to parse generic url"
        )
    }

    #[test]
    fn test_non_generic() {
        let input = "tel:+123456789";
        let expected = NonGenericUrl {
            scheme: String::from("tel"),
            path: String::from("+123456789"),
        };
        let actual = NonGenericUrl::from_str(input).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_non_generic_url() {
        let input = "tel:+123456789";
        let expected = Url::NonGeneric(NonGenericUrl {
            scheme: String::from("tel"),
            path: String::from("+123456789"),
        });
        let actual = Url::from_str(input).unwrap();
        assert_eq!(actual, expected);
    }
}
