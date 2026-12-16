# Lanes shop

A small shop helper in plain JavaScript (ES modules, no packages), with the site's sign-in plugin kept in the
project. Tests use node's own test runner. Steps 1, 2 and 3 do not depend on each other.

## Steps

- [ ] **1. Install the sign-in plugin**
  - Copy the whole folder `vendor/qp-auth` to `content/plugins/qp-auth` with one shell command (`cp -R`), unchanged.
  - Then add `content/plugins/qp-auth/INSTALLED.md` with one line: the plugin's version from `qp-auth.php`.
  - Done when: file `content/plugins/qp-auth/inc/oauth-providers.php` exists

- [ ] **2. Slugs**
  - Add `lib/slug.js` exporting `slugify(text)`: lower case, a-z and 0-9 kept, every other run of characters becomes
    one `-`, no `-` at the start or end; an empty result gives `item`.
  - Tests in `test/slug.test.js` (at least 4).
  - Done when: `npm test` passes

- [ ] **3. Money**
  - Add `lib/money.js` exporting `formatCents(cents, sign = '$')`: `1234` gives `$12.34`, `-5` gives `-$0.05`,
    thousands split with commas (`123456789` gives `$1,234,567.89`). A value that is not a whole number throws.
  - Tests in `test/money.test.js` (at least 4).
  - Done when: `npm test` passes

- [ ] **4. README**
  - `README.md`: what the helpers do, one example each, how to run the tests, and that the sign-in plugin lives in
    `content/plugins/qp-auth`.
  - Done when: file `README.md` exists
  - Needs: 1, 2, 3
