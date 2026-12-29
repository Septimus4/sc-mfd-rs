# Third-party software

SC MFD (Rust) is free software under the GNU General Public License, version 3 or (at your option) any later version.
See `LICENSE`.

Parts of it come from an earlier program under the MIT License. Its notice is kept here, as that license requires:

```
MIT License

Copyright (c) 2026 poxin13

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The program is built from these Rust crates, each under its own license (all compatible with the GPL). Their source
code is on https://crates.io, and `Cargo.lock` lists the exact versions.

| Crates | License |
|---|---|
| serde_json, base64, flate2, miniz_oxide, png, log, regex-lite, url, idna, percent-encoding, form_urlencoded, indexmap, hashbrown, smallvec, memchr, itoa, once_cell, crc32fast, fdeflate, simd-adler32, adler2, bitflags, cfg-if, libm, httpdate, chunked_transfer, ascii | MIT or Apache 2.0 |
| fontdue, ttf-parser | MIT or Apache 2.0 / MIT |
| tiny_http, ureq, native-tls, schannel | MIT or Apache 2.0 / MIT |
| windows-sys, windows-targets, windows-link | MIT or Apache 2.0 |
| ICU4X crates (icu_*, zerovec, yoke, tinystr, litemap, writeable, zerotrie, potential_utf, utf8_iter) | Unicode License v3 |

Text is drawn with a font that's already on your PC (Bahnschrift, Consolas, Lucida Console or Courier New, from Windows); no font is
included in the program.

## Code and data from other projects

### PYAM Executive Hangar Status Tracker, by Xyxyll

The exec hangar widget works out the hangar's cycle the same way as [exec.xyxyll.com](https://exec.xyxyll.com), and
reads its timings from the site's `app.js`. That code is under the MIT License:

```
MIT License

Copyright (c) 2025 Xyxyll

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### Star Citizen Wiki

`scmfd/ships.json`, the list of ship names and ejection seats, is made from the
[Star Citizen Wiki](https://star-citizen.wiki)'s data, which is under
[CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/). The list is shared under the same license.

Star Citizen is a trademark of Cloud Imperium Rights LLC. This project is not made by, endorsed by or connected to
Cloud Imperium Games, Roberts Space Industries or WINCTRL. It doesn't include any of the game's files: the
telemetry's format is read from your own copy of the game when the app runs, and kept only on your PC. For when that
can't be read, the app has a list of the 5.0 messages' names, types and numbers (`docs/telemetry-schema-live.proto`),
written from Cloud Imperium Games' public SDK. The SDK itself is under their Star Citizen Developer Terms and Licence.

### The WINCTRL MCDU and UFC protocols: dcs-signal-converter and WwDevicesDotnet

`src/mcdu.rs` drives the MCDU's text screen as described in
[dcs-signal-converter](https://github.com/cbass2404/dcs-signal-converter)'s `docs/PROTOCOL-WINCTRL.md` (the frame, the
grid's format table, the key bits) and uses its copy of the font upload's packet map,
`assets/mcdu/font-packet-map-3x31.json`. The glyphs in it are our own, drawn at run time from Consolas. That project is
under the MIT License. `src/ufc.rs` drives the CarrierAce UFC's segment glass the same way, from the same project's
notes and its segment map, `assets/ufc/ufc1.json` (which bit lights which segment of each character; the project
worked it out from how SimAppPro drives the panel):

```
MIT License

Copyright (c) 2026 Cory Bass

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

Both took the grid, the key map and the packet map from [WwDevicesDotnet](https://github.com/landre-cerp/WwDevicesDotnet)
(`Winctrl/README.md`, `Winctrl/Mcdu/KeyboardMap.cs`, `Resources/WinctrlFontPacketMap-3x31.json`), under the
BSD 3-Clause License:

```
BSD 3-Clause License

Copyright (c) 2025, Andrew Whewell, Laurent André

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### The WINCTRL FCU, EFIS and ECAM protocols: winctrl-xplane-plugin

`src/fcu.rs` and `src/ecam.rs` follow the notes in
[rswilem/winctrl-xplane-plugin](https://github.com/rswilem/winctrl-xplane-plugin): the product ids, the lamp numbers,
the FCU and EFIS glass reports (their headers, the segment bits of each digit and the flag bits) and the key bytes.
No code was copied; the reports were written again from those notes, in Rust. That project is under the GNU General
Public License, version 3, the same licence as this app (see [LICENSE](LICENSE)).

### MOZA's CDUs: MobiFlight, moza-fcd-py and JoystickProfiler2

`src/moza.rs` drives the MOZA MA3F and MB7F. Their serial protocol is ported from the MobiFlightMoza library of
[MobiFlight-Connector](https://github.com/MobiFlight/MobiFlight-Connector) and from its Python port,
[moza-fcd-py](https://github.com/kysuther/moza-fcd-py); the bytes its tests expect are those projects' own tests'. Both
are under the MIT License:

```
MIT License

Copyright (c) 2016-2022 MobiFlight, Sebastian Moebius
Copyright (c) 2026 moza_fcd contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The FMP18's button numbers are facts read from
[JoystickProfiler2](https://github.com/Holdi601/JoystickProfiler2)'s device lists. None of its code is used.
