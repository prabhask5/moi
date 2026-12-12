#!/usr/bin/env python3
"""`moi uninstall` at a terminal, with every question answered "remove": a yes to each [y/N] (at a
terminal a list chosen with the arrow keys, `❯ Yes` or `> Yes` without colour, where a typed y
picks Yes), and the word each "Type … to delete" asks for (tests/e2e/whole-after.sh). Prints the
whole conversation and exits with moi's code.
"""
import os
import pty
import re
import sys

pid, fd = pty.fork()
if pid == 0:
    os.execvp("moi", ["moi", "uninstall"])

seen = b""
answered = 0
while True:
    try:
        chunk = os.read(fd, 4096)
    except OSError:
        break
    if not chunk:
        break
    sys.stdout.buffer.write(chunk)
    sys.stdout.flush()
    seen += chunk
    text = seen.decode(errors="replace")
    word = re.search(r"Type (\S+) to delete it, or Enter to keep it: $", text)
    name = re.search(r"Type the server's name \((\S+)\),? (?:to delete them, )?or Enter to keep them: $", text)
    if word:
        os.write(fd, word.group(1).encode() + b"\n")
    elif name:
        os.write(fd, name.group(1).encode() + b"\n")
    elif text.endswith("[y/N] "):
        os.write(fd, b"y\n")
    elif re.search(r"(?m)^\s*(\x1b\[[0-9;]*[A-Za-z])*(❯|>) (\x1b\[[0-9;]*m)*(Yes|No)", text) and re.search(r"(Yes|No)(\x1b\[0m)?$", text):
        os.write(fd, b"y")
    else:
        continue
    answered += 1
    seen = b""

_, status = os.waitpid(pid, 0)
print(f"\n({answered} questions answered)")
sys.exit(os.waitstatus_to_exitcode(status))
