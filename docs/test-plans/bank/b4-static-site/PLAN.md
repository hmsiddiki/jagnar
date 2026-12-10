# Bakery site

A static site for a small bakery: plain HTML and CSS, no build tools. The site is already served for checking by a
small server the owner keeps running on port 4300 (`python3 -m http.server 4300` in this folder).

## Steps

- [ ] **1. Home page**
  - `index.html`: the bakery's name "Rosa's Bakery", a short welcome, opening hours (Mon-Sat 7:00-18:00), and a link
    to the menu page. Styles in `style.css` (one shared file); readable on a phone-width window.
  - Done when: http://127.0.0.1:4300/ shows "Rosa's Bakery" and the opening hours in the browser

- [ ] **2. Menu page**
  - `menu.html`: a table of at least 6 baked goods with prices, the same header and footer as the home page, and a
    link back home.
  - Done when: http://127.0.0.1:4300/menu.html shows the table, and the links between the two pages work in the
    browser with no errors

- [ ] **3. Contact form**
  - `contact.html`: a form with name, email and message; the browser itself checks that all three are filled and the
    email looks right (HTML attributes, no script). Link it from both other pages.
  - Done when: in the browser, sending the empty form is refused, and all three pages link to each other
