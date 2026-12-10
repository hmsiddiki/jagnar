# b8: qp-auth on a copy of qpfixbase

The owner's real plan `content/plugins/qp-auth/PLAN-1-BUILD.md`, run on a copy of the qpfixbase site and its
database (never the site itself). `tools/bank-win.ps1 b8` makes the copy at
`E:\Wnmp\nginx-bins\default\www\bank-qpfixbase` with the database `bank_qpfixbase` and the copy's `config.php` and
`site_url` pointed at them. Run steps 1 and 2, then stop the run.
