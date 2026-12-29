# Use a stateful WorkItem test double

**Status:** accepted

Use `InMemoryAzureClient` for operation tests. Seed collections or inject
failures through the client. A successful update must survive a subsequent
read. Check the revision and apply the patch under the same lock.

Proposal 0013 suggested removing patch application. That would make stale
revision and read-after-write tests unreliable. Keep only the behavior the
tests require. Use SDK loopback tests for wire formats and HTTP failures.
