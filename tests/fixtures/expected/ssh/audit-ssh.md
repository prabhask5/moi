
- ✗ sshd accepts passwords, and it answers at the public name ssh.example.com: `moi ssh up` turns that off, or says why it cannot
- ✗ sshd lets root log in with a password, and it answers at the public name ssh.example.com: set `PermitRootLogin prohibit-password` or `no`
