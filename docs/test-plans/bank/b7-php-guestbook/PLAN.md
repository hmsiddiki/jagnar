# Guestbook

A guestbook in plain PHP (no framework) with a MariaDB database. The site is served by the local nginx at
http://localhost/bank-guestbook/ and uses the database `bank_guestbook` (login in `config.php`). There is no test
runner yet.

## Steps

- [ ] **1. Sign the guestbook**
  - `index.php` lists the entries (newest first). Add a form under the list: name (required, at most 60 characters)
    and message (required, at most 500), posted to `sign.php`, which saves the entry with the time and goes back to
    the list. Every output is escaped; the form carries a CSRF token kept in the session.
  - `tests/run.php`: a plain PHP test script (no packages) for the checks on the fields; it prints `OK <n>` when all
    pass and exits 1 on a failure.
  - Done when: `php tests/run.php` passes, and in the browser a new entry posted on http://localhost/bank-guestbook/
    shows at the top of the list

- [ ] **2. Moderation**
  - `admin.php`: asks for the admin password (`ADMIN_PASSWORD` in `config.php`), then lists the entries with a Delete
    button each (POST, CSRF token). A wrong password waits one second and says so.
  - Tests in `tests/run.php` for the password check.
  - Done when: `php tests/run.php` passes, and in the browser an entry deleted in admin.php is gone from the list

- [ ] **3. Pages**
  - The list shows 10 entries per page with Newer and Older links (`?page=2`); a page past the end shows the last one.
  - Done when: in the browser, with 25 entries, page 3 shows 5 entries and its Newer link goes to page 2
  - Needs: 1
