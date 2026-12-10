# Short links

A tiny short-link service in plain JavaScript (ES modules, no packages). Tests use node's own test runner.

## Steps

- [ ] **1. Link store**
  - Add `src/store.js` exporting `createStore(file)` with `add(url)` (gives back a 6-character code made of a-z and
    0-9), `get(code)` (the url or null) and `all()`. Links are kept in the JSON file given; a missing file is an empty
    store. A url that is not http or https is refused with an error.
  - Tests in `test/store.test.js` (at least 4), each with its own file in the system's temp folder.
  - Done when: `npm test` passes

- [ ] **2. Web server**
  - Add `src/server.js` exporting `start(port, file)`: `POST /links` with a JSON body `{"url": "..."}` answers 201 and
    `{"code": "..."}`; `GET /<code>` answers 302 to the url, or 404. A bad url answers 400.
  - `server.js` at the project root starts it on the port in the PORT environment variable, else 4180.
  - Tests in `test/server.test.js` start it on port 0 (any free port) and stop it afterwards.
  - Done when: `npm test` passes

- [ ] **3. README**
  - `README.md`: what it does, how to start it, one curl example for each route, how to run the tests.
  - Done when: file `README.md` exists
  - Needs: 1, 2
