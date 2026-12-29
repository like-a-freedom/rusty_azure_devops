---
name: on-prem
description: "Use with the core guide for Azure DevOps Server and TFS configuration, API compatibility, and permissions."
---

# Azure DevOps Server

Use the collection URL, for example `https://tfs.example.com/tfs/DefaultCollection`.
For work item discussion, use `ado-cli comments <ID>`. The client drops `fields`
from the request when `--expand` is set. After a lost comment response, read the discussion before posting again.

For API versions, comment fallback, certificates, and dashboard permissions,
run `ado-cli skills get on-prem --ref references/limitations.md`.
Pull requests use the same collection URL and have their own REST profile and
permissions; that reference lists the version mapping, fixture limits and the
Code scope the repository routes and pull request writes need.
