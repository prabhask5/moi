#!/usr/bin/env python3
"""Runs a command on a terminal of its own and answers its questions, as a person would.

    at-terminal.py 'text of a question=answer' … -- command …

A question is the command's output having stopped without a line end. One that contains a given
text gets that answer, any other gets Enter. Everything the terminal showed goes to stdout.
"""
import os
import pty
import select
import sys

split = sys.argv.index("--")
answers = [a.split("=", 1) for a in sys.argv[1:split]]
pid, fd = pty.fork()
if pid == 0:
    os.execvp(sys.argv[split + 1], sys.argv[split + 1:])
seen = b""
asked = 0  # how much of the output has been answered
while True:
    ready, _, _ = select.select([fd], [], [], 2.0)
    if ready:
        try:
            data = os.read(fd, 65536)
        except OSError:
            break
        if not data:
            break
        seen += data
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()
        continue
    tail = seen[asked:]
    if not tail or tail.endswith(b"\n"):
        continue  # working, not asking
    text = tail.decode(errors="replace")
    answer = next((a for q, a in answers if q in text), "")
    os.write(fd, (answer + "\n").encode())
    asked = len(seen)
_, status = os.waitpid(pid, 0)
sys.exit(os.waitstatus_to_exitcode(status))
