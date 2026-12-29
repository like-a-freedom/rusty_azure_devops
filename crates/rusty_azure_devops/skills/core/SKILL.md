---
name: core
description: "Use ado-cli for Azure DevOps WorkItems, WIQL and saved queries, dashboards, widgets, Git branches, pull request authoring, review and completion."
---

# Azure DevOps CLI

1. Check connectivity or the default project with `ado-cli status --json` when needed. Use `ado-cli <command> --help` for flags and `--json` for parsing.
2. Load only the reference for the current step with `ado-cli skills get core --ref references/<file>.md`.
3. Before an authorized write, verify the project and target. Use the current revision when supported. Read back the result. If the outcome is uncertain, check what persisted before retrying. For a create, search for the new object first.

- [Commands](references/commands.md) for command selection, authentication, JSON results or errors.
- [Fields](references/fields.md) for field names and description round-trips.
- [WIQL](references/wiql.md) for ad hoc search or saved queries.
- [Dashboards](references/dashboards.md) for scope, widgets, layout and recovery.
- [Pull requests](references/pull-requests.md) for branches, authoring, review, associations, merge readiness and completion.

For Azure DevOps Server or TFS, load `ado-cli skills get on-prem`.
