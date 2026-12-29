---
name: on-prem
description: "Use with the core guide for Azure DevOps Server and TFS configuration, API compatibility, and permissions."
---

# Azure DevOps Server

Start with the collection URL and verify connectivity with `ado-cli status --json`.

For discussion, use `ado-cli comments <ID>`. For expanded reads, remember that the client drops `fields` when `--expand` is set.

Load [Server limitations](references/limitations.md) only to diagnose API versions, field selection, comment fallback, certificates, dashboard or Git permissions.

`ado-cli skills get on-prem --ref references/limitations.md`
