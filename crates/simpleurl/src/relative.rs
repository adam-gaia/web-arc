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

use crate::generic::GenericUrl;
use crate::{UrlPath, url_path};

#[derive(Debug, Eq, PartialEq)]
pub struct RelativeUrl {
    path: UrlPath,
}

impl RelativeUrl {
    pub fn new(path: UrlPath) -> Self {
        Self { path }
    }
}

impl RelativeUrl {
    pub fn relative_to(self, base: GenericUrl) -> GenericUrl {
        let new = GenericUrl::new(
            base.scheme().cloned(),
            base.authority().cloned(),
            Some(self.path),
        );
        new
    }
}

impl FromStr for RelativeUrl {
    type Err = ParseError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        relative_url.parse(s).map_err(|e| ParseError::from_parse(e))
    }
}

impl Display for RelativeUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.path.to_string())
    }
}

pub fn relative_url(s: &mut &str) -> Result<RelativeUrl> {
    seq! {RelativeUrl{
        path: url_path
    }}
    .parse_next(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    // TODO
}
