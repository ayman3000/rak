A user reports: applying this diff with rak's `apply_patch` tool says it succeeded, but the SQL comment is
still in the file afterwards. The statement change did apply.

The file `schema.sql` before:

    -- drop the old table first
    DROP TABLE users;
    CREATE TABLE users (id INTEGER);

The diff (made with `diff -u`):

    --- a/schema.sql
    +++ b/schema.sql
    @@ -1,3 +1,2 @@
    --- drop the old table first
    -DROP TABLE users;
    +DROP TABLE IF EXISTS users;
     CREATE TABLE users (id INTEGER);

Expected afterwards:

    DROP TABLE IF EXISTS users;
    CREATE TABLE users (id INTEGER);

Find the cause in this codebase and fix it. Keep the existing tests passing; add a test for the bug.
