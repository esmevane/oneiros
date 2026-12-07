use crate::*;

/// An HTTP call built from a request type and its [`ResourceRoute`].
///
/// Each placeholder in the route template is filled from the request
/// field it names, path-encoded. GET and DELETE send the
/// remaining fields as the query string, form-encoded the way the
/// server's `Query<Request>` decodes them. POST and PUT send the whole
/// request as the JSON body, because their handlers decode the full
/// request from it.
#[derive(Debug)]
pub(crate) struct RouteCall {
    method: ResourceMethod,
    tier: ResourceTier,
    path: String,
    body: Option<serde_json::Value>,
}

impl RouteCall {
    pub(crate) fn of<R>(request: &R) -> Result<Self, ClientError>
    where
        R: ResourceRoute + serde::Serialize,
    {
        let method = R::method();
        let tier = R::tier();
        let template = R::template();
        let invalid = |error: &dyn core::fmt::Display| {
            ClientError::InvalidRequest(format!("{}: {error}", template.path()))
        };

        match method {
            ResourceMethod::Get | ResourceMethod::Delete => {
                let query = serde_urlencoded::to_string(request).map_err(|e| invalid(&e))?;
                let mut fields: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
                    .into_owned()
                    .collect();
                let path = template
                    .fill(|field| {
                        let index = fields.iter().position(|(key, _)| key == field)?;
                        Some(fields.remove(index).1)
                    })
                    .map_err(|e| invalid(&e))?;

                let path = if fields.is_empty() {
                    path
                } else {
                    let query = form_urlencoded::Serializer::new(String::new())
                        .extend_pairs(&fields)
                        .finish();
                    format!("{path}?{query}")
                };

                Ok(Self {
                    method,
                    tier,
                    path,
                    body: None,
                })
            }
            ResourceMethod::Post | ResourceMethod::Put => {
                let body = serde_json::to_value(request).map_err(|e| invalid(&e))?;
                let path = template
                    .fill(|field| match body.get(field)? {
                        serde_json::Value::String(value) => Some(value.clone()),
                        serde_json::Value::Number(value) => Some(value.to_string()),
                        serde_json::Value::Bool(value) => Some(value.to_string()),
                        _ => None,
                    })
                    .map_err(|e| invalid(&e))?;

                Ok(Self {
                    method,
                    tier,
                    path,
                    body: Some(body),
                })
            }
        }
    }

    /// Send over `client`, or its host-tier client for host-tier routes.
    pub(crate) async fn send(&self, client: &Client) -> Result<Vec<u8>, ClientError> {
        let client = match self.tier {
            ResourceTier::Project => client,
            ResourceTier::Host => client.host_tier(),
        };
        match (self.method, &self.body) {
            (ResourceMethod::Get, _) => client.get(&self.path).await,
            (ResourceMethod::Delete, _) => client.delete(&self.path).await,
            (ResourceMethod::Post, body) => client.post(&self.path, body).await,
            (ResourceMethod::Put, body) => client.put(&self.path, body).await,
        }
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &str {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_call_fills_placeholders_and_queries_the_rest() {
        let removal: RemoveTexture = RemoveTexture::builder_v1()
            .name(TextureName::new("a#b"))
            .build()
            .into();
        assert_eq!(RouteCall::of(&removal).unwrap().path(), "/textures/a%23b");

        let listing: ListCognitions = ListCognitions::builder_v1()
            .query("#317 a+b".to_string())
            .build()
            .into();
        assert_eq!(
            RouteCall::of(&listing).unwrap().path(),
            "/cognitions?query=%23317+a%2Bb&limit=10&offset=0"
        );

        let listing: ListSlices = ListSlices::builder_v1().build().into();
        assert_eq!(RouteCall::of(&listing).unwrap().path(), "/slices");
    }
}
