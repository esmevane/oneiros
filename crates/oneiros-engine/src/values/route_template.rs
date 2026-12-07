use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

/// A route's path template.
///
/// Each placeholder carries two names: the URL parameter, which the router
/// mounts and the API documents, and the request field that fills it.
/// `{agent}` uses one name for both. `{name=key}` documents a `name`
/// parameter filled from the request's `key` field.
///
/// The parameter name is public API, since it becomes the generated
/// client's argument name, so it's chosen for that reader. The field name
/// belongs to the request type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteTemplate(String);

/// One placeholder in a [`RouteTemplate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RouteParam<'a> {
    /// The URL parameter's name, as documented.
    pub(crate) name: &'a str,
    /// The request field that fills it.
    pub(crate) field: &'a str,
}

enum Piece<'a> {
    Literal(&'a str),
    Param(RouteParam<'a>),
}

impl RouteTemplate {
    pub(crate) fn new(source: impl Into<String>) -> Self {
        Self(source.into())
    }

    /// The placeholders, in path order.
    pub(crate) fn params(&self) -> Vec<RouteParam<'_>> {
        self.pieces()
            .filter_map(|piece| match piece {
                Piece::Param(param) => Some(param),
                Piece::Literal(_) => None,
            })
            .collect()
    }

    /// The path as the router mounts it and the API documents it, with
    /// each placeholder reduced to its parameter name.
    pub(crate) fn path(&self) -> String {
        self.pieces()
            .map(|piece| match piece {
                Piece::Literal(literal) => literal.to_string(),
                Piece::Param(param) => format!("{{{}}}", param.name),
            })
            .collect()
    }

    /// The path with each placeholder replaced by `value(field)`,
    /// path-encoded.
    pub(crate) fn fill(
        &self,
        mut value: impl FnMut(&str) -> Option<String>,
    ) -> Result<String, String> {
        self.pieces()
            .map(|piece| match piece {
                Piece::Literal(literal) => Ok(literal.to_string()),
                Piece::Param(param) => value(param.field)
                    .map(|value| PathSegment(&value).to_string())
                    .ok_or_else(|| format!("no `{}` field to fill the path", param.field)),
            })
            .collect()
    }

    fn pieces(&self) -> impl Iterator<Item = Piece<'_>> {
        let mut rest = self.0.as_str();
        core::iter::from_fn(move || {
            if rest.is_empty() {
                return None;
            }
            match rest.find('{') {
                Some(0) => {
                    let end = rest
                        .find('}')
                        .unwrap_or_else(|| panic!("unclosed placeholder in {rest:?}"));
                    let placeholder = &rest[1..end];
                    rest = &rest[end + 1..];
                    let (name, field) = placeholder
                        .split_once('=')
                        .unwrap_or((placeholder, placeholder));
                    Some(Piece::Param(RouteParam { name, field }))
                }
                Some(start) => {
                    let literal = &rest[..start];
                    rest = &rest[start..];
                    Some(Piece::Literal(literal))
                }
                None => {
                    let literal = rest;
                    rest = "";
                    Some(Piece::Literal(literal))
                }
            }
        })
    }
}

impl core::fmt::Display for RouteTemplate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Characters escaped in a path segment: the URL standard's path-segment
/// set, plus `%` so a literal `%41` isn't decoded, and `\`, which URL
/// parsers treat as `/` in `http` URLs.
const PATH_SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'`')
    .add(b'{')
    .add(b'}');

/// A path segment, percent-encoded for a URL path — a space becomes `%20`
/// (not form encoding's `+`), and `/ ? # %` are escaped.
pub(crate) struct PathSegment<'a>(pub(crate) &'a str);

impl core::fmt::Display for PathSegment<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        utf8_percent_encode(self.0, PATH_SEGMENT).fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_template_names_parameters_and_fields() {
        let template = RouteTemplate::new("/experiences/{id=key}/sensation/{agent}");

        assert_eq!(template.path(), "/experiences/{id}/sensation/{agent}");
        assert_eq!(
            template.params(),
            [
                RouteParam {
                    name: "id",
                    field: "key"
                },
                RouteParam {
                    name: "agent",
                    field: "agent"
                },
            ]
        );
    }

    #[test]
    fn route_template_fills_from_fields_with_path_encoding() {
        let template = RouteTemplate::new("/textures/{name=key}");

        assert_eq!(
            template.fill(|field| (field == "key").then(|| "a b#c?d/e%41".to_string())),
            Ok("/textures/a%20b%23c%3Fd%2Fe%2541".to_string())
        );
        assert_eq!(
            template.fill(|_| None),
            Err("no `key` field to fill the path".to_string())
        );
    }

    #[test]
    fn path_segment_escapes_reserved_characters() {
        assert_eq!(
            PathSegment("a b#c?d/e%41+f\\g é").to_string(),
            "a%20b%23c%3Fd%2Fe%2541+f%5Cg%20%C3%A9"
        );
    }
}
