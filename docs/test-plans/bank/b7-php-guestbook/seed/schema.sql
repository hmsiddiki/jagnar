CREATE TABLE IF NOT EXISTS entries (
  id INT AUTO_INCREMENT PRIMARY KEY,
  name VARCHAR(60) NOT NULL,
  message VARCHAR(500) NOT NULL,
  created_at DATETIME NOT NULL
) DEFAULT CHARSET=utf8mb4;
INSERT INTO entries (name, message, created_at) VALUES
 ('Test Customer', 'Lovely place, will come back.', '2026-12-01 10:00:00'),
 ('Second Visitor', 'Great coffee.', '2026-12-02 11:30:00');
