# Dashboard REST fixtures

The [dashboard integration tests](../../dashboard_integration.rs) and application
tests read these sanitized responses. They check wire formats. See the
[verification record](../../../../../docs/SPEC.md#10-verification-status)
for the scope of live testing.

## Rules

1. **Every ID, name, URL and GUID in here is synthetic.** The GUIDs reuse the
   `10000000-0000-4000-8000-0000000000xx` block reserved for fixtures so no
   real project, team, dashboard, widget or query can be addressed by them.
2. **Fixture provenance is explicit.** Most shapes follow Microsoft's
   documented samples. The Query Tile response is sanitized from a Server 2020
   response; its IDs, names, URL and query GUID are replaced with synthetic
   values. Profile manifests link to the documentation used for version
   mapping and endpoint suffixes.
3. **The same response fixtures are currently exercised for 6.0, 7.0 and
   7.1.** This tests profile selection and parsing against those shapes; it
   does not establish that every server release returns identical responses.
4. A fixture is never edited to make a test pass. If a test needs a different
   shape, add a new fixture and record its source.

## Provenance per file

| File | Shape source |
|---|---|
| `profiles/6.0.json`, `profiles/7.0.json`, `profiles/7.1.json` | [REST API index](https://learn.microsoft.com/en-us/rest/api/azure/devops/?view=azure-devops-rest-7.1) for the server→version mapping; preview suffixes from [dashboards/list](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/dashboards/list?view=azure-devops-rest-7.1) and the pinned Microsoft Python client at tag `86c9a559` |
| `responses/list_dashboards.json` | [List Dashboards sample](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/dashboards/list?view=azure-devops-rest-7.1) |
| `responses/get_dashboard_with_widgets.json` | [Get Dashboard](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/dashboards/get?view=azure-devops-rest-7.1) |
| `responses/get_dashboard_without_widgets.json` | same endpoint with the optional `widgets` property absent — models the older Server that does not embed the collection |
| `responses/get_widgets.json` | [Get Widgets sample](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/widgets/get-widgets?view=azure-devops-rest-7.1), including the documented `ETag` response header value `Widgets-list-eTag` recorded in the test |
| `responses/get_widget.json` | [Update Widget sample](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/widgets/update-widget?view=azure-devops-rest-7.1) — nested `dashboard.eTag` and the `eTag` increment |
| `responses/get_widget_settings_null.json` | same endpoint with `settings: null` — models an upstream that reports an explicit null rather than omitting the property |
| `responses/query_tile_widget.json` | **shape captured from a real Server 2020 Query Tile** (ids, names and the query GUID replaced with the fixture block). The settings keys — `queryId`, `queryName`, `defaultBackgroundColor`, `colorRules`, `lastArtifactName` — and `settingsVersion 1.0.0` are what the server stores and returns; the position is the server's 1-based cell |
| `responses/widget_types.json` | [Get Widget Types](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/widget-types/get-widget-types?view=azure-devops-rest-7.1) and the [widget catalog](https://learn.microsoft.com/en-us/azure/devops/report/dashboards/widget-catalog) entry for Query Tile; the second entry deliberately omits `contributionId` to model a catalog that only exposes the deprecated `typeId` |
| `responses/teams.json` | [Get Teams](https://learn.microsoft.com/en-us/rest/api/azure/devops/core/teams/get?view=azure-devops-rest-7.1) |
| `responses/query.json` | [Get Query](https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/queries/get?view=azure-devops-rest-7.1) |
| `errors/version_mismatch.json` | **synthetic.** Microsoft documents no error body for a rejected dashboard api-version; the message text is taken from the regression note in `tests/api_version_on_prem.rs`. The exact body is not claimed as a server fact. |

## Not modelled here

- The stale-ETag failure body — Microsoft does not document a stable body; tests classify by HTTP status.
- The DELETE response body — Microsoft documents both 200 with a Dashboard body and 204 without a body; `profiles/*.json` records `[200, 204]` and the test accepts either.
