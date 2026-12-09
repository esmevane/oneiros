use std::marker::PhantomData;

use aide::{
    openapi::{
        Parameter, ParameterData, ParameterSchemaOrContent, PathStyle, ReferenceOr, SchemaObject,
    },
    operation::OperationInput,
    transform::TransformOperation,
};
use schemars::JsonSchema;
use serde_json::Value;

use crate::*;

/// Documents a route's path parameters. `resource_root!` hands one to every
/// routed request's `ResourceDocs`, so `docs.transform(op)` declares them.
pub(crate) type PathDocs = for<'a> fn(TransformOperation<'a>) -> TransformOperation<'a>;

pub(crate) fn document_path<R>(op: TransformOperation<'_>) -> TransformOperation<'_>
where
    R: ResourceRoute + JsonSchema,
{
    op.input::<PathParams<R>>()
}

/// The path parameters of `R`'s route: one per placeholder in its
/// template, named as the template names it, with the schema of the
/// request field that fills it.
///
/// A placeholder whose field `R` doesn't have is a broken route, so it
/// panics when the router is built rather than documenting nothing.
struct PathParams<R>(PhantomData<R>);

impl<R: ResourceRoute + JsonSchema> OperationInput for PathParams<R> {
    fn operation_input(
        ctx: &mut aide::generate::GenContext,
        operation: &mut aide::openapi::Operation,
    ) {
        let template = R::template();
        let params = template.params();
        if params.is_empty() {
            return;
        }

        // Read the field schemas from a scratch generator, so documenting a
        // path doesn't also publish the request type as a component.
        let mut scratch = ctx.schema.clone();
        let request = scratch.subschema_for::<R>();
        let fields = latest_properties(scratch.definitions(), request.as_value());

        for param in params {
            let schema = fields
                .and_then(|fields| fields.get(param.field))
                .unwrap_or_else(|| {
                    panic!(
                        "{template}: {} has no `{}` field to fill `{{{}}}`",
                        core::any::type_name::<R>(),
                        param.field,
                        param.name,
                    )
                });
            publish_refs(scratch.definitions(), ctx.schema.definitions_mut(), schema);

            operation
                .parameters
                .push(ReferenceOr::Item(Parameter::Path {
                    parameter_data: ParameterData {
                        name: param.name.into(),
                        description: None,
                        required: true,
                        format: ParameterSchemaOrContent::Schema(SchemaObject {
                            json_schema: serde_json::from_value(schema.clone())
                                .expect("field schema is a schema"),
                            example: None,
                            external_docs: None,
                        }),
                        deprecated: None,
                        example: None,
                        examples: Default::default(),
                        explode: None,
                        extensions: Default::default(),
                    },
                    style: PathStyle::Simple,
                }));
        }
    }
}

/// The fields of a request's latest version. A versioned request is an
/// untagged `anyOf` of its versions, latest first.
fn latest_properties<'a>(
    definitions: &'a serde_json::Map<String, Value>,
    schema: &'a Value,
) -> Option<&'a serde_json::Map<String, Value>> {
    let schema = resolve(definitions, schema)?;
    match schema.get("anyOf").and_then(|versions| versions.get(0)) {
        Some(latest) => latest_properties(definitions, latest),
        None => schema.get("properties")?.as_object(),
    }
}

fn resolve<'a>(
    definitions: &'a serde_json::Map<String, Value>,
    schema: &'a Value,
) -> Option<&'a Value> {
    match schema.get("$ref").and_then(Value::as_str) {
        Some(reference) => definitions.get(reference.rsplit('/').next()?),
        None => Some(schema),
    }
}

/// Copy every definition `schema` refers to, transitively, from the scratch
/// generator into the published one.
fn publish_refs(
    scratch: &serde_json::Map<String, Value>,
    published: &mut serde_json::Map<String, Value>,
    schema: &Value,
) {
    match schema {
        Value::Object(object) => {
            if let Some(name) = object
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|reference| reference.rsplit('/').next())
                && !published.contains_key(name)
                && let Some(definition) = scratch.get(name)
            {
                published.insert(name.to_string(), definition.clone());
                publish_refs(scratch, published, definition);
            }
            for value in object.values() {
                publish_refs(scratch, published, value);
            }
        }
        Value::Array(items) => {
            for item in items {
                publish_refs(scratch, published, item);
            }
        }
        _ => {}
    }
}
