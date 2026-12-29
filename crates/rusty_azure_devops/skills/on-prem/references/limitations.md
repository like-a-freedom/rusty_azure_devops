# On-prem limitations

One row per quirk: what breaks, and what to do instead. Everything here
applies to Azure DevOps Server (on-prem TFS). Azure DevOps Services URLs at
`dev.azure.com` and the legacy `*.visualstudio.com` host are not affected.

| Quirk | What happens | What to do instead |
|---|---|---|
| `$expand` and `fields` cannot be combined | The server rejects the combination, so the client drops `fields` when `expand` is set and the server returns every field | Use `--expand relations` on its own. Detailed search fetches Relations and selects fields locally |
| `expand=Comments` is not supported | The request fails | Use `ado-cli comments <ID>`, which reads the thread through the dedicated comments API. `--expand All` uses that same API and reuses the thread when combined with `--comments` |
| The comments API needs a different API version | It requires `6.0-preview`, not `6.0` | Nothing to do. The client handles this. You never pass a version yourself |
| The comments API needs the project in the URL | `…/{collection}/{project}/_apis/wit/workItems/{id}/comments`. Without the project segment the server answers 404, even when the thread is empty | Comments on creation use the project you supplied. Standalone commands use `ADO_DEFAULT_PROJECT` or read `System.TeamProject` if no default exists |
| `add-comment` may fall back to history | Only HTTP 405 or 501 on the comments route permits a write to `System.History`. A 404 can indicate a missing project or WorkItem | Check the project and WorkItem on 404. After a lost response check the thread before resubmitting |
| The REST API version is downgraded | The SDK rewrites `7.1-preview` to the configured version. With no version configured, an on-prem endpoint defaults to `6.0` | Nothing to do. Set `ADO_API_VERSION` only if the server needs a different one |
| `VssVersionOutOfRangeException: the requested REST API version of 7.1 is out of range` | The config pins `ADO_API_VERSION` to a version this server does not support, so SDK calls (`create-work-item`, `update-work-item`, `search`) get a 400 while reads still work | Set `ADO_API_VERSION` to a version the server accepts (this one tops out at `6.0`), or drop the setting and let the on-prem default apply |
| The base URL needs the collection path | `https://host/tfs/DefaultCollection`. Omitting the collection produces a 404 or 401 | Include the collection, and set `ADO_DEFAULT_PROJECT` so the project segment is never empty |
| A self-signed certificate is rejected | TLS validation fails | Set `ADO_CA_CERT` to the CA certificate in PEM or DER form |
| Dashboard commands answer `401` with an empty body | The PAT has no dashboard scope. Core, Work Item and wiki reads still return `200`, so the token looks fine | Create a PAT with the **Team Dashboard** scope: `Read` to list and read, `Read & manage` to write. The CLI reports `unauthenticated` and its hint names the scope |
| Dashboard api-versions are per resource family | Dashboards use `X.Y-preview.3`, widgets `X.Y-preview.2`, the widget catalog `X.Y-preview.1`, Core and WIT the plain `X.Y` | Nothing to do. Set `ADO_API_VERSION` to `6.0`, `7.0` or `7.1` to match the server release and the client adds the suffix. An unsupported value disables only the dashboard commands (`unsupported_api_version`); Work Item commands keep working |
| The dashboard REST profile may be untested | Known profile mapping: Server 2020 uses `6.0`, Server 2022 uses `7.0`, and Server 2022.1 uses `7.1`. This mapping does not change the client default: on-prem defaults to `6.0`; Azure DevOps Services defaults to `7.1` | Set `ADO_API_VERSION` only when the target server profile is known. A local value outside `6.0`, `7.0` and `7.1` disables dashboard commands with `unsupported_api_version`. An HTTP 400 from a server for a supported version string reports `upstream_rejected`; do not infer another version from a generic failure |
| Pull request endpoints have their own REST profile | The client defaults to `6.0` on Server and `7.1` on Services, accepts `ADO_API_VERSION` values `6.0`, `7.0` and `7.1`, and pins each endpoint family itself. An unsupported value disables only the pull request commands with `unsupported_api_version` | Set `ADO_API_VERSION` only to a version the server is known to accept. Work Item and dashboard commands keep their own rules |
| Pull request discovery needs Code (Read) | The repository and refs routes answer `401` or `403` when the PAT lacks the Code scope, even if Work Items remain readable | Create or update the PAT with **Code (Read)** for the project and repositories. Repository permissions are separate from dashboard and Work Item permissions |
| Pull request writes need Code (Read & Write) | Create, update, abandon, reactivate, thread creation and comment moderation answer `401` or `403` when the PAT only has Code (Read). Read-only checks (branches, scope, current state) still succeed first | Grant **Code (Read & Write)** for the target project and repository. After a lost response (`write_outcome_unknown`), read or search the target instead of repeating the write |
| Pull request routes on Server are fixture-tested only | Synthetic HTTP fixtures exercise the `6.0`, `7.0` and `7.1` request shapes; live E2E against a specific Server release has not been recorded | Treat a refusal as `upstream_rejected` or `unsupported_api_version` and report the profile evidence; do not infer another version from a generic failure |
| Iteration endpoints may be absent on old servers | A server without iteration support answers the iterations/changes routes with `404` or an error; the command reports `not_found` or `upstream_rejected` | Do not retry with another version automatically. Check the server profile and use the web interface when iterations are unavailable |

## Checking which server you are on

```bash
ado-cli status --show-secrets
```

The reported base URL identifies cloud Services when it uses
`dev.azure.com/<org>` or the legacy `<org>.visualstudio.com` host. A URL such as
`host/tfs/Collection` is an on-prem collection.
