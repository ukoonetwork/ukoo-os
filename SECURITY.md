# Security

Ukoo OS runs on your own computer and keeps a memory of your conversations there, so a flaw can expose someone's private life. Please report one privately.

## Reporting a vulnerability

Use GitHub's private reporting: this repository's Security tab, then "Report a vulnerability". If you can't, write to support@ukoo.network. Please don't open a public issue. You'll hear back within 7 days, and we'll agree a date to publish with you, normally within 90 days.

## What's in scope

- the engine's local server (`ukoo talk`, `ukoo chat`, `ukoo serve`) and the face page;
- the memory: its encryption, export, import and forgetting;
- `ukoo setup`'s downloads and their checks;
- the Mac and Windows apps and their installers;
- what leaves the computer: web lookups, maps, downloads.

Wrong or harmful answers from Fren are bugs: open an issue. A flaw in a model, Ollama or another project goes to its makers.

## Known limits

- The Mac app is signed ad hoc, not with a Developer ID, so macOS asks before opening it, and it loads libraries from `~/.ukoo` without checking who signed them. Another program running as you could put one there and use the microphone and camera permission you gave Ukoo. Signing and notarisation will close this.
- The engine starts its own model server (llama.cpp's `llama-server`) on a free local port with a fresh key each time. The rover link's port (9090) has no key: on a computer shared with other accounts, another account could take that port first.
- Documents for the Library are read by PDFium inside the engine itself.

## Supported versions

The latest release only.
