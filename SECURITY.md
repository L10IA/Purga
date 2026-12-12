# Security policy / Política de seguridad

## Reporting a vulnerability

Please **do not open a public issue** for security problems. Report them privately through GitHub's
[private vulnerability reporting](../../security/advisories/new) for this repository.
Include the version (commit), what you found and how to reproduce it. You will get an answer within 7 days.

Para informar de un problema de seguridad, **no abras una incidencia pública**: usa el aviso privado de
vulnerabilidades de GitHub (enlace de arriba).

## What Purga touches

Purga is designed to be safe to run on a personal machine:

- **No network, with one opt-in exception.** Everything is read from local files and Windows APIs. The only connection is the optional ElevenLabs credits check:
  - It exists only after you add an ElevenLabs API key from the widget menu. The key is read from the clipboard (which is then cleared) and stored in Windows Credential Manager as `Purga/ElevenLabs`, never in `purga.ini` or logs.
  - Every 15 minutes Purga sends `GET https://api.elevenlabs.io/v1/user/subscription` with the key in the `xi-api-key` header, over HTTPS through WinHTTP with Windows' certificate validation. The key is sent to no other host.
  - From the reply it keeps only the plan name, credits used, credit limit and reset time, in memory.
  - A key with only the `user_read` permission is enough. *ElevenLabs: quitar la clave* deletes it from Credential Manager.
- **Read-only access to the AI tools' data.** JSONL logs are opened read-only. Antigravity's SQLite databases are opened read-only through Windows' own `winsqlite3.dll`.
- **Credential files are read only to identify accounts.** From `~/.codex/auth.json` it keeps only the account id and the e-mail claim from the `id_token`. From `~/.claude.json` and Antigravity's `app_storage.json` it keeps only the signed-in e-mail. Tokens, passwords, prompts and replies are never stored or shown.
- **The *Sign in* button starts the tool's official sign-in, never its own.**
  - It runs `claude.exe auth login --email=<e-mail>`, `codex.exe login` or `Antigravity.exe` directly (`std::process::Command`, no shell), so nothing is parsed as a command.
  - Arguments are fixed. The e-mail must match a strict pattern (it starts with a letter or digit, then only letters, digits and `. _ % + - @`), otherwise it is dropped.
  - Executables are accepted only from a local fixed disk (`X:\…`), never from network or relative paths or alternate data streams, and only with the exact expected file name.
  - Purga does not read the program's output and never handles passwords or tokens; you sign in on the service's own page in your browser.
- **Ending processes** happens only after you confirm it in the process panel. Purga refuses to end critical Windows processes and itself, checks the process creation time so a reused PID is never hit, and does not descend into `explorer.exe` when ending a process tree. *Run as administrator* relaunches Purga through the standard Windows elevation prompt.
- **What it writes:**
  - `purga.ini` next to the executable: settings, plus account names, ids and e-mails.
  - `%LOCALAPPDATA%\Purga\tokens.cache`: token counts, file offsets, and account ids and e-mails.
  - `%USERPROFILE%\.claude\purga\limites.txt`, only if you use `purga-linea.exe` as Claude Code's status line: the 5-hour and weekly plan percentages and their reset times. `purga-linea` reads the status line JSON from standard input, keeps only `rate_limits`, and passes the same input to the command in `linea-original.txt` (a command you put there yourself) through `cmd /c`.
  - An `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value named `Purga`, only if you enable *Start with Windows*.

  Delete the first two files to remove all local state.

## Supported versions

Only the latest commit on `main` receives fixes.
