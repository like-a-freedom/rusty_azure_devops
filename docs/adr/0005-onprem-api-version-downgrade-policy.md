# Adapt SDK requests to the configured endpoint

**Status:** accepted

The generated WIT and Core clients supply their own routes and API versions.
Some Server installations reject `7.1-preview`. Keep SDK models and adapt
requests centrally in `AzureSdkClientBuilder`.

`NormalizeSdkPath` removes empty path segments. An organization already
present in the endpoint appears once. For a collection endpoint,
`DowngradeApiVersionPolicy` changes `7.1-preview` to the configured version,
defaulting to `6.0`. Apply these policies to read and write clients.

Server discussions need `6.0-preview` and a project segment. Use the direct
fallback there. Dashboards and Git have separate version profiles. See
[ADR-0018](0018-dashboard-rest-client-boundary.md) and
[ADR-0019](0019-pull-request-boundary.md).
