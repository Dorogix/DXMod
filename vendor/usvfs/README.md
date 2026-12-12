# usvfs binaries (vendored)

`0.5.6.1/` holds the four usvfs binaries DXMod loads at runtime. They must stay together in one
folder: `usvfs_x64.dll` injects itself and starts `usvfs_proxy_x86.exe` for 32-bit children from
the folder of the loaded DLL.

- Origin: copied unchanged from a Mod Organizer 2 **2.5.2** installation (2026-11-14); the same
  binaries ship with MO2 2.5.2, and the source is the usvfs tag v0.5.6.1 (link below).
- Version: 0.5.6.1 (PE FileVersion of every file).
- Project: usvfs, https://github.com/ModOrganizer2/usvfs
- License: GPL-3.0-or-later (usvfs headers; DXMod is GPL-3.0-or-later as well).

| File | Size (bytes) | SHA-256 |
|---|---|---|
| `usvfs_x64.dll` | 1854976 | `E2B766F418575021B9D350F384195CE6F23173169B37222CDEF3D7FE5495F8B5` |
| `usvfs_x86.dll` | 1583616 | `C89D9587C7F725927F3CE03076E85AF2DFD134909D6D769455BE3D21E086A478` |
| `usvfs_proxy_x64.exe` | 1089024 | `186FA5F2B60C8A1F4E7AAFD323D3131111866E58BB25BDE91429A1C1B4D3DEF4` |
| `usvfs_proxy_x86.exe` | 890368 | `CC41543F444C0441C93B1476CB09A55192651661231A1AE71F2CA115829CBAC0` |

Notes:
- The DLL links its CRT statically, so memory it allocates must never be freed by DXMod.
  `doryx-vfs` therefore never calls `usvfsGetVFSProcessList2`.
- To build usvfs from source instead, keep all four outputs from one build in one folder.
