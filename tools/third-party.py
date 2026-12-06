# Regenerates THIRD-PARTY.md: Rust crates from cargo metadata, bundled third-party files listed by hand below.
# Usage (repository root): python tools/third-party.py
import io, json, subprocess

meta = json.loads(subprocess.check_output(
    ['cargo', 'metadata', '--format-version', '1', '--manifest-path', 'src-tauri/Cargo.toml'], encoding='utf-8'))
rows = sorted({(p['name'], p['version'], p.get('license') or 'see repository', p.get('repository') or '')
               for p in meta['packages'] if p['name'] != 'nuttle'})
by = {}
for n, v, lic, repo in rows: by.setdefault(lic, 0); by[lic] += 1

out = ['# Third-party software', '',
       'Nuttle is built on the work of others. This file lists what ships inside the app and under which licence.', '',
       '## Bundled in this repository', '',
       '| Component | Where | Licence |', '| --- | --- | --- |',
       '| driver.js | `server/vendor/driver.js`, `driver.css` | MIT |',
       '| xterm.js and the fit addon | `server/vendor/xterm*.{js,css}` | MIT (`server/vendor/xterm-LICENSE.txt`) |',
       '| Inter typeface | `server/vendor/inter-latin.woff2` | SIL Open Font License 1.1 (`server/vendor/Inter-OFL.txt`) |',
       '| SILK speech codec (decoder) | `src-tauri/vendor/silk/` | BSD-style, Skype Limited (`src-tauri/vendor/silk/LICENSE-silk-rs` and the headers of each source file) |',
       '| hudsucker (patched) | `src-tauri/vendor/hudsucker/` | MIT or Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`) |',
       '', '## Rust crates', '',
       'Compiled into the app from crates.io. %d crates; licences as declared by each crate:' % len(rows), '',
       '| Licence | Crates |', '| --- | --- |']
out += ['| %s | %d |' % (lic, n) for lic, n in sorted(by.items(), key=lambda x: -x[1])]
out += ['', '<details><summary>Full list</summary>', '', '| Crate | Version | Licence |', '| --- | --- | --- |']
out += ['| %s | %s | %s |' % (('[%s](%s)' % (n, repo)) if repo else n, v, lic) for n, v, lic, repo in rows]
out += ['', '</details>', '']
io.open('THIRD-PARTY.md', 'w', encoding='utf-8', newline='\n').write('\n'.join(out))
print(len(rows), 'crates;', {k: v for k, v in sorted(by.items(), key=lambda x: -x[1])[:8]})
flag = [(n, lic) for n, v, lic, repo in rows if any(k in lic for k in ('GPL', 'SSPL', 'BUSL', 'Commons-Clause')) and 'LGPL' not in lic and ' OR ' not in lic]
print('licences to review:', flag)
