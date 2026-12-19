# Security

## Supported versions

Use the main branch until the first release. After that, only the latest
release receives security fixes.

## Reporting a problem

Use the repository's Security tab to submit a private vulnerability report.
Include the version, platform, command and a minimal public input.
Keep your KIPRIS key, cache files and local paths out of reports.
Wait for a coordinated fix before posting details in public.

In scope: the KIPRIS key appearing in output, cache, errors or logs; requests
to hosts other than `plus.kipris.or.kr`, `patents.google.com` and the
configured index; an HTTP fallback or followed redirect for KIPRIS; a cache or
index file written outside its folder; crashes on malformed XML, HTML or index
files.

Not a vulnerability: reading a public index or Google Patents page you asked
for, or Google blocking requests. Treat patent text as untrusted data.
