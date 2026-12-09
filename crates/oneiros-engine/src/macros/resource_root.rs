/// Generates `impl ResourceRoot for $root` from a simple variant list.
///
/// The dispatch calls each leaf's `Annotated<ResourceMeta>` and
/// `Annotated<ResourceHandler>` impls — the data comes from
/// `#[annotation(...)]` on the leaf structs, not from macro arguments.
///
/// Every leaf in `operations` also gets a `ResourceRoute` impl, linking the
/// request type to its method, tier, and full URL template under this
/// root; its path parameters are documented from that template; and its
/// `ClientRequest` is derived from that route (see [`RouteCall`]). Mark a
/// leaf `#[custom_client]` to write its `ClientRequest` by hand instead,
/// with `resource_requests!`, when its wire shape isn't its own fields.
///
/// [`RouteCall`]: crate::RouteCall
///
/// Variants not listed in `operations` get `None` — they're CLI-only or
/// internal operations without HTTP routes or skills.
///
/// # Syntax
///
/// ```ignore
/// resource_root! {
///     ActorRequest => {
///         label: "actors",
///         purpose: "Manage actors within a tenant",
///         operations: [CreateActor, GetActor, ListActors],
///     }
/// }
///
/// // For requests whose client is written by hand:
/// resource_root! {
///     StorageRequest => {
///         label: "storage",
///         purpose: "Archive artifacts",
///         operations: [UploadStorage, #[custom_client] GetStorage],
///     }
/// }
///
/// // For domains with CLI-only operations that have skills but no routes:
/// resource_root! {
///     ProjectRequest => {
///         label: "projects",
///         purpose: "Manage projects on this host",
///         operations: [CreateProject, GetProject, ListProjects],
///         skills: [ExportProject, ImportProject, ReplayProject],
///     }
/// }
/// ```
macro_rules! resource_root {
    (
        $root:ident => {
            label: $label:literal,
            purpose: $purpose:literal,
            operations: [ $( $(#[$client:ident])? $leaf:ident ),* $(,)? ]
            $(, skills: [ $( $skill_leaf:ident ),* $(,)? ] )?
            $(, prefix: $prefix:literal)?
            $(,)?
        }
    ) => {
        impl $crate::ResourceRoot for $root {
            const LABEL: &'static str = $label;
            const PURPOSE: &'static str = $purpose;
            $(const PREFIX: &'static str = $prefix;)?

            fn meta_for(kind: <Self as kinded::Kinded>::Kind) -> Option<$crate::ResourceMeta> {
                #[allow(unreachable_patterns)]
                match kind {
                    $(
                        <$root as kinded::Kinded>::Kind::$leaf => Some(<$leaf as noteworthy::Annotated<$crate::ResourceMeta>>::data()),
                    )*
                    $(
                        $(
                            <$root as kinded::Kinded>::Kind::$skill_leaf => Some(<$skill_leaf as noteworthy::Annotated<$crate::ResourceMeta>>::data()),
                        )*
                    )?
                    _ => None,
                }
            }

            fn handler_for(kind: <Self as kinded::Kinded>::Kind) -> Option<$crate::ResourceHandler> {
                #[allow(unreachable_patterns)]
                match kind {
                    $(
                        <$root as kinded::Kinded>::Kind::$leaf => Some(<$leaf as noteworthy::Annotated<$crate::ResourceHandler>>::data()),
                    )*
                    _ => None,
                }
            }

            fn path_docs_for(kind: <Self as kinded::Kinded>::Kind) -> Option<$crate::PathDocs> {
                #[allow(unreachable_patterns)]
                match kind {
                    $(
                        <$root as kinded::Kinded>::Kind::$leaf => Some($crate::document_path::<$leaf>),
                    )*
                    _ => None,
                }
            }
        }

        $(
            impl $crate::ResourceRoute for $leaf {
                fn method() -> $crate::ResourceMethod {
                    <$leaf as noteworthy::Annotated<$crate::ResourceHandler>>::data().method
                }

                fn tier() -> $crate::ResourceTier {
                    <$leaf as noteworthy::Annotated<$crate::ResourceHandler>>::data().tier
                }

                fn template() -> $crate::RouteTemplate {
                    <$root as $crate::ResourceRoot>::template(
                        <$leaf as noteworthy::Annotated<$crate::ResourceMeta>>::data().path,
                    )
                }
            }

            $crate::macros::__resource_client!($leaf $(, $client)?);
        )*
    };
}

/// Internal helper for `resource_root!`: derive a leaf's `ClientRequest`
/// from its route, unless it's marked `#[custom_client]`.
macro_rules! __resource_client {
    ($leaf:ident) => {
        impl $crate::ClientRequest for $leaf {
            type Error = $crate::ClientError;

            async fn execute_request(
                &self,
                client: &$crate::Client,
            ) -> Result<Vec<u8>, Self::Error> {
                $crate::RouteCall::of(self)?.send(client).await
            }
        }
    };
    ($leaf:ident, custom_client) => {};
}

pub(crate) use __resource_client;
pub(crate) use resource_root;
