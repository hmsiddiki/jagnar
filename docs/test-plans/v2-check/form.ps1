# A throwaway window for the V2 drive check: a text box, a check box, a long list to scroll, a button.
Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form
$f.Text = 'Jagnar V2 check'; $f.Width = 520; $f.Height = 420; $f.StartPosition = 'Manual'; $f.Left = 200; $f.Top = 150; $f.TopMost = $true
$t = New-Object Windows.Forms.TextBox; $t.Name = 'Words'; $t.AccessibleName = 'Words'; $t.Left = 20; $t.Top = 20; $t.Width = 460
# A one-line WinForms text box ignores Ctrl+A (checked 2026-12-04: Notepad takes Jagnar's ctrl+a fine), so it selects all here.
$t.Add_KeyDown({ if ($_.Control -and $_.KeyCode -eq 'A') { $t.SelectAll(); $_.SuppressKeyPress = $true } })
$c = New-Object Windows.Forms.CheckBox; $c.Text = 'Remember me'; $c.Left = 20; $c.Top = 60; $c.Width = 200
$b = New-Object Windows.Forms.Button; $b.Text = 'Press me'; $b.Left = 20; $b.Top = 95; $b.Width = 120
$l = New-Object Windows.Forms.Label; $l.Text = 'not pressed'; $l.Left = 160; $l.Top = 100; $l.Width = 200
$b.Add_Click({ $l.Text = 'pressed' })
$x = New-Object Windows.Forms.ListBox; $x.AccessibleName = 'Rows'; $x.Left = 20; $x.Top = 135; $x.Width = 460; $x.Height = 200
1..200 | ForEach-Object { [void]$x.Items.Add("Row $_") }
$f.Controls.AddRange(@($t, $c, $b, $l, $x))
[void]$f.ShowDialog()
