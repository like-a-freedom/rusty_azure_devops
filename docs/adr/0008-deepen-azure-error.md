# Classify WorkItem errors at the adapter

**Status:** accepted

`AzureError` separates configuration, unsupported behavior and `HttpError`.
Map HTTP 409 and 412 to `Conflict`. Classify SDK validation refusals as
`Rejected`. Report an ambiguous write as `WriteOutcomeUnknown` so callers
can inspect the target before another attempt.

The SDK and direct reads discard raw response values on decode errors.
Local validation can still explain an invalid input. Keep the confirmed
WorkItem ID when a later comment fails. See [the error contract](../SPEC.md#7a-workitem-project-query-and-comment-tools).
