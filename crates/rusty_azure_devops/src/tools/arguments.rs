//! Preserve DTO schemas while routing decoding failures through each tool
//! family's structured error contract. No operation runs after a refusal.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use super::{DashboardError, PrError, WorkItemFailure};

pub(super) struct Arguments<T, E = WorkItemFailure>(pub Result<T, E>);

pub(super) type DashboardParameters<T> = Arguments<T, DashboardError>;
pub(super) type PullRequestParameters<T> = Arguments<T, PrError>;

impl<T, E> Arguments<T, E> {
    pub async fn call<R, SourceError: Into<E>, F: Future<Output = Result<R, SourceError>>>(
        self,
        operation: impl FnOnce(T) -> F,
    ) -> Result<R, E> {
        operation(self.0?).await.map_err(Into::into)
    }
}

impl<T: JsonSchema, E> JsonSchema for Arguments<T, E> {
    fn schema_name() -> Cow<'static, str> {
        T::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

trait ArgumentError: Sized {
    fn validate(_value: &Value) -> Result<(), Self> {
        Ok(())
    }
    fn invalid(field: &str, detail: String) -> Self;
}

impl<'de, T: DeserializeOwned, E: ArgumentError> Deserialize<'de> for Arguments<T, E> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let params = E::validate(&value).and_then(|()| {
            serde_json::from_value(value).map_err(|error| {
                E::invalid("arguments", format!("cannot decode arguments: {error}"))
            })
        });
        Ok(Self(params))
    }
}

impl ArgumentError for WorkItemFailure {
    fn invalid(field: &str, detail: String) -> Self {
        Self::invalid_arguments(format!("{field}: {detail}"))
    }
}

impl ArgumentError for DashboardError {
    fn validate(value: &Value) -> Result<(), Self> {
        reject_nulls(value, "arguments", |path| {
            path.ends_with(".configuration.settings")
        })
    }

    fn invalid(field: &str, detail: String) -> Self {
        Self::invalid_input(field, detail)
    }
}

impl ArgumentError for PrError {
    fn validate(value: &Value) -> Result<(), Self> {
        reject_nulls(value, "arguments", |_| false)
    }

    fn invalid(field: &str, detail: String) -> Self {
        Self::invalid_input(field, detail)
    }
}

fn reject_nulls<E: ArgumentError>(
    value: &Value,
    path: &str,
    allowed: fn(&str) -> bool,
) -> Result<(), E> {
    match value {
        Value::Null if !allowed(path) => {
            Err(E::invalid(path, "must be omitted instead of null".into()))
        }
        Value::Array(items) => items
            .iter()
            .enumerate()
            .try_for_each(|(index, item)| reject_nulls(item, &format!("{path}[{index}]"), allowed)),
        Value::Object(fields) => fields
            .iter()
            .try_for_each(|(name, value)| reject_nulls(value, &format!("{path}.{name}"), allowed)),
        _ => Ok(()),
    }
}
