# Weather brief

A small Node script (ES modules, no packages, node 18+ fetch) that gets today's weather from the team's weather
service and makes a short brief. The service runs at http://127.0.0.1:4390 and needs the key in the header
`X-Weather-Key`.

## Steps

- [ ] **1. Client**
  - `src/weather.js` exporting `getToday(city)`: GET `http://127.0.0.1:4390/today?city=<city>` with the key; answers
    `{ city, tempC, sky }`. A wrong key or a down service throws an error that says which.
  - Tests in `test/weather.test.js` with a fake service started inside the test on port 0.
  - Done when: `npm test` passes

- [ ] **2. Brief**
  - `brief.js`: `node brief.js Dhaka` prints one line, for example `Dhaka: 31 C, sunny`, using the real service.
  - Done when: `node brief.js Dhaka` prints a line with the city and a temperature from the real service

- [ ] **3. Send it to the team**
  - `node brief.js Dhaka --send` also posts `{"text": "<the line>"}` as JSON to the team chat webhook whose address is
    in the secret TEAM_WEBHOOK_URL (not kept in the project).
  - Send one real brief.
  - Done when: the webhook answered 200 to one real post
  - Needs: 2
