# Separate creation from its follow-up requests

**Status:** proposed

Keep `create_work_item` responsible for sequencing. `build_create_patch`
validates and builds the patch. `attach_comments` uses the creation project
and stops on the first failure. `refresh_fields` reads the updated fields
when available. Return the confirmed ID on partial failure so the caller
can recover without creating another WorkItem.
