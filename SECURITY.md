# Security Policy / Política de seguridad

## Supported versions

| Version | Supported |
|---------|-----------|
| 0.x     | ✅        |

## Reporting a vulnerability / Reportar una vulnerabilidad

Please **do not open a public issue** for security problems.
Use GitHub's private reporting instead: **Security → Report a vulnerability** in this repository.

Por favor **no abras un issue público** para problemas de seguridad.
Usa el reporte privado de GitHub: **Security → Report a vulnerability** en este repositorio.

## Security design / Diseño de seguridad

- 100% offline: no network access, no telemetry.
- Runs with the current user's permissions only: it never requests elevation and never writes to policy keys (`...\Policies\...`), it only *reads* them to report whether a policy is active.
- Writes only to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (optional "start with Windows") and to `%APPDATA%\wallpaper-setter\config.txt`.
- The configuration file is plain text and parsed defensively: unknown or invalid lines are ignored.
- Release executables are built by GitHub Actions from the tagged source.
