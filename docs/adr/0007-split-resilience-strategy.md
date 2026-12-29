# Separate read retries from Server fallback

**Status:** accepted

This decision supersedes ADR-0001. The original interface forced cloud
clients and tests to supply a fallback even when they only needed retries.

`RetryStrategy` supplies the read retry policy. `OnPremFallback` handles
direct Server requests. Its `get` walks versions, `get_with_api_version` pins
one and `post_json` sends a comment. Cloud clients omit the fallback.
Tests can replace either dependency independently.

The write SDK client disables retries. An explicit authorization refusal
can permit another Basic credential form on Server. Only 405 or 501 on the
comment route permits a History patch. Reconcile ambiguous outcomes by reading.
