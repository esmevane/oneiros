/// Hand-written `impl ClientRequest` for requests marked `#[custom_client]`
/// in `resource_root!` — the escape hatch for requests whose wire shape
/// isn't their own fields. Every other routed request derives its client
/// from its route.
///
/// ```ignore
/// resource_requests! {
///     GetStorage => |this, client| { /* ... */ },
/// }
/// ```
macro_rules! resource_requests {
    ($($request:ident => |$this:ident, $client:ident| { $($inner:tt)* }),* $(,)?) => {
        $(
            impl crate::ClientRequest for $request {
                type Error = crate::ClientError;

                async fn execute_request(
                    &self,
                    client: &crate::Client,
                ) -> Result<Vec<u8>, Self::Error> {
                    let $this = self;
                    let $client = client;
                    $($inner)*
                }
            }
        )*
    };
}

pub(crate) use resource_requests;
