// Writes how the installers register the preview app with Windows: an NSIS hook file and a WiX fragment.
// Usage: node registration.mjs <folder to write to>
//
// The app is only offered in "Open with". Tauri's own `fileAssociations` isn't used, because its NSIS installer makes
// the app the default for every extension listed.

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const EXTENSIONS = `
  png jpg jpeg gif webp bmp ico avif heic heif svg icns
  pdf docx hwp hwpx
  ttf otf ttc woff woff2
  md markdown mdx html htm xhtml
  json jsonc json5 jsonl ndjson geojson yaml yml xml plist
  txt log ini cfg conf toml diff patch
  rs py rb go c h cpp hpp cc hh cxx cs java js mjs cjs jsx ts tsx mts cts css php swift kt scala lua pl r sql
  sh bash zsh bat ps1 m mm d hs erl clj lisp groovy tex
`.trim().split(/\s+/);

const EXE = "ctxcairn-preview.exe";
const NAME = "CtxCairn Preview";
const CLASS = "CtxCairn.Preview";
const APP = `Software\\Classes\\Applications\\${EXE}`;

/// [key, value name, value], with DIR standing for the install folder.
const values = [
  [APP, "FriendlyAppName", NAME],
  [`${APP}\\DefaultIcon`, "", `"DIR${EXE}",0`],
  [`${APP}\\shell\\open\\command`, "", `"DIR${EXE}" "%1"`],
  ...EXTENSIONS.map((ext) => [`${APP}\\SupportedTypes`, `.${ext}`, ""]),
  [`Software\\Classes\\${CLASS}`, "", NAME],
  [`Software\\Classes\\${CLASS}\\DefaultIcon`, "", `"DIR${EXE}",0`],
  [`Software\\Classes\\${CLASS}\\shell\\open\\command`, "", `"DIR${EXE}" "%1"`],
  ...EXTENSIONS.map((ext) => [`Software\\Classes\\.${ext}\\OpenWithProgids`, CLASS, ""]),
];

const nsisText = (text) => text.replaceAll("$", "$$").replaceAll('"', '$\\"').replaceAll("DIR", "$INSTDIR\\");
// Tells Explorer the associations changed (SHCNE_ASSOCCHANGED).
const NOTIFY = "  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'";
const nsis = `; Written by packaging/windows/registration.mjs
!macro NSIS_HOOK_PREINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\\${EXE}" "${NAME}"
!macroend

!macro NSIS_HOOK_POSTINSTALL
${values.map(([key, name, value]) => `  WriteRegStr SHCTX "${key}" "${name}" "${nsisText(value)}"`).join("\n")}
  CreateShortcut "$SMPROGRAMS\\${NAME}.lnk" "$INSTDIR\\${EXE}"
${NOTIFY}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\\${EXE}" "${NAME}"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey SHCTX "${APP}"
  DeleteRegKey SHCTX "Software\\Classes\\${CLASS}"
${EXTENSIONS.map((ext) => `  DeleteRegValue SHCTX "Software\\Classes\\.${ext}\\OpenWithProgids" "${CLASS}"
  DeleteRegKey /ifempty SHCTX "Software\\Classes\\.${ext}\\OpenWithProgids"
  DeleteRegKey /ifempty SHCTX "Software\\Classes\\.${ext}"`).join("\n")}
  Delete "$SMPROGRAMS\\${NAME}.lnk"
${NOTIFY}
!macroend
`;

const xml = (text) => text.replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("DIR", "[INSTALLDIR]");
const wix = `<?xml version="1.0" encoding="utf-8"?>
<!-- Written by packaging/windows/registration.mjs -->
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Fragment>
    <DirectoryRef Id="INSTALLDIR">
      <Component Id="PreviewRegistration" Guid="5E0B7C0C-6C0B-4B52-9E53-6B1C6D0F2A71" Win64="yes">
${values
  .map(([key, name, value], i) => `        <RegistryValue Root="HKLM" Key="${key}" ${name ? `Name="${name}" ` : ""}Type="string" Value="${xml(value)}"${i === 0 ? ' KeyPath="yes"' : ""} />`)
  .join("\n")}
      </Component>
    </DirectoryRef>
    <DirectoryRef Id="ApplicationProgramsFolder">
      <Component Id="PreviewShortcut" Guid="0D0B3A53-3C5E-4E0E-8B0B-1F6C2F4B8D12">
        <Shortcut Id="PreviewStartMenuShortcut" Name="${NAME}" Target="[INSTALLDIR]${EXE}" WorkingDirectory="INSTALLDIR" />
        <RegistryValue Root="HKCU" Key="Software\\CtxCairn\\Preview" Name="Start Menu Shortcut" Type="integer" Value="1" KeyPath="yes" />
      </Component>
    </DirectoryRef>
  </Fragment>
</Wix>
`;

const out = process.argv[2];
mkdirSync(out, { recursive: true });
writeFileSync(join(out, "preview.nsh"), nsis);
writeFileSync(join(out, "preview.wxs"), wix);
