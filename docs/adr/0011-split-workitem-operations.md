# Separate links and comments from WorkItem operations

**Status:** accepted

A link removal needs a fresh revision and an unambiguous index.
A discussion read may require several pages. The two workflows have
different failures and recovery steps.

`LinkOperations` coordinates Relation changes. `CommentOperations` owns
standalone discussion calls. `WorkItemOperations` retains the initial comments
that belong to the creation sequence. Inject the same WorkItem port into all three.
