<?php
require __DIR__ . '/db.php';
$rows = db()->query('SELECT name, message, created_at FROM entries ORDER BY created_at DESC, id DESC')->fetchAll();
?><!doctype html>
<html><head><meta charset="utf-8"><title>Guestbook</title></head>
<body>
<h1>Guestbook</h1>
<?php foreach ($rows as $r): ?>
  <div class="entry"><b><?= htmlspecialchars($r['name']) ?></b> <small><?= $r['created_at'] ?></small>
  <p><?= htmlspecialchars($r['message']) ?></p></div>
<?php endforeach; ?>
</body></html>
