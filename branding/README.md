# branding

Logos placed in this folder (PNG, JPEG or TIFF) appear in the desktop app's
**Logo** menu and can be used with the *Logo watermark* and *Logo side*
signature styles. The display name comes from the file name, so
`Acme-Corp.png` is listed as "Acme Corp".

Everything in this folder except this README is ignored by git, so private
company logos stay out of the public repository. `package.sh` and
`package.ps1` copy the folder into the packaged app when it contains images,
which produces an internal build with the logos preinstalled.

Logos on a white background are fine: near-white pixels are made transparent
and empty borders are trimmed automatically.
