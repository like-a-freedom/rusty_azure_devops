# Architecture decisions

Each record describes a boundary and its rationale. A proposal can have
an implementation without a formal approval. Numbers remain stable.

| Record | Decision | Status |
|---|---|---|
| [0002](0002-split-ado-service.md) | Share operations across adapters | accepted |
| [0003](0003-inmemory-azure-client.md) | Use a stateful WorkItem test double | accepted |
| [0004](0004-remove-handler-schema-inspection.md) | Test schemas through the public MCP interface | accepted |
| [0005](0005-onprem-api-version-downgrade-policy.md) | Adapt SDK requests to the configured endpoint | accepted |
| [0006](0006-patch-document-module.md) | Build JSON Patch documents in the domain | accepted |
| [0007](0007-split-resilience-strategy.md) | Separate read retries from Server fallback | accepted |
| [0008](0008-deepen-azure-error.md) | Classify WorkItem errors at the adapter | accepted |
| [0009](0009-tool-surface-contract.md) | Keep one tool inventory | accepted |
| [0010](0010-split-operations-module.md) | Organize operations by domain | accepted |
| [0011](0011-split-workitem-operations.md) | Separate links and comments from WorkItem operations | accepted |
| [0012](0012-unify-cli-mcp-parameter-construction.md) | Share creation parameters across CLI and MCP | proposed |
| [0014](0014-extract-orchestration-from-create-work-item.md) | Separate creation from its follow-up requests | proposed |
| [0015](0015-declarative-module-registry.md) | Assemble operation modules in one place | proposed |
| [0016](0016-cli-login.md) | Manage credentials through the CLI | proposed |
| [0017](0017-cli-agent-skills.md) | Ship versioned guides and load references on demand | proposed |
| [0018](0018-dashboard-rest-client-boundary.md) | Dashboard REST client boundary | accepted |
| [0019](0019-pull-request-boundary.md) | Azure Repos pull request boundary | accepted |

ADR-0007 replaces the combined strategy in 0001. ADR-0003 records why the
test double retains the stateful behavior questioned in proposal 0013.
