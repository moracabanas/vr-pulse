import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { extname, join, relative, resolve } from 'node:path';

const ROOT = resolve(import.meta.dirname, '..');
const IGNORED_DIRS = new Set(['.git', 'target', 'dist', 'node_modules', '.verification-evidence']);
const SOURCE_ROOTS = ['crates', 'scripts'];
const REQUIRED_FEATURE_FILES = ['.pstack/skills/verify-app/features/feature-map.md'];

function walkFiles(dirPath, collected = []) {
  if (!existsSync(dirPath)) {
    return collected;
  }
  for (const entry of readdirSync(dirPath)) {
    if (IGNORED_DIRS.has(entry)) {
      continue;
    }
    const fullPath = join(dirPath, entry);
    const info = statSync(fullPath);
    if (info.isDirectory()) {
      walkFiles(fullPath, collected);
    } else {
      collected.push(fullPath);
    }
  }
  return collected;
}

function scanRustOrJs(source, isRust) {
  const comments = [];
  const codeWithoutStrings = [];
  let line = 1;
  let i = 0;

  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1] ?? '';

    if (isRust && (ch === 'r' || ch === 'b') && (next === '"' || next === '#' || (ch === 'b' && next === 'r'))) {
      let j = i;
      if (source[j] === 'b') j += 1;
      if (source[j] === 'r') {
        let hashes = 0;
        let k = j + 1;
        while (source[k] === '#') {
          hashes += 1;
          k += 1;
        }
        if (source[k] === '"') {
          codeWithoutStrings.push('"');
          k += 1;
          while (k < source.length) {
            if (source[k] === '\n') {
              line += 1;
              codeWithoutStrings.push('\n');
            } else {
              codeWithoutStrings.push(' ');
            }
            if (source[k] === '"') {
              let closeHashes = 0;
              while (closeHashes < hashes && source[k + 1 + closeHashes] === '#') {
                closeHashes += 1;
              }
              if (closeHashes === hashes) {
                codeWithoutStrings.push('"');
                i = k + 1 + hashes;
                break;
              }
            }
            k += 1;
          }
          if (k >= source.length) {
            i = source.length;
          }
          continue;
        }
      }
    }

    if (ch === '"' || (!isRust && (ch === "'" || ch === '`'))) {
      const quote = ch;
      codeWithoutStrings.push(quote);
      i += 1;
      while (i < source.length) {
        const cur = source[i];
        if (cur === '\\') {
          if (source[i + 1] === '\n') line += 1;
          codeWithoutStrings.push('  ');
          i += 2;
          continue;
        }
        if (cur === '\n') {
          line += 1;
          codeWithoutStrings.push('\n');
          i += 1;
          continue;
        }
        if (cur === quote) {
          codeWithoutStrings.push(quote);
          i += 1;
          break;
        }
        codeWithoutStrings.push(' ');
        i += 1;
      }
      continue;
    }

    if (isRust && ch === "'" && source[i + 1] === '\\') {
      codeWithoutStrings.push("'  '");
      i += 2;
      while (i < source.length && source[i] !== "'") {
        i += 1;
      }
      i += 1;
      continue;
    }

    if (isRust && ch === "'" && source[i + 2] === "'") {
      codeWithoutStrings.push("' '");
      i += 3;
      continue;
    }

    if (ch === '/' && next === '/') {
      comments.push({ line, kind: 'line' });
      while (i < source.length && source[i] !== '\n') {
        i += 1;
      }
      continue;
    }

    if (ch === '/' && next === '*') {
      comments.push({ line, kind: 'block' });
      i += 2;
      while (i < source.length) {
        if (source[i] === '\n') {
          line += 1;
          codeWithoutStrings.push('\n');
        }
        if (source[i] === '*' && source[i + 1] === '/') {
          i += 2;
          break;
        }
        i += 1;
      }
      continue;
    }

    if (ch === '\n') {
      line += 1;
    }
    codeWithoutStrings.push(ch);
    i += 1;
  }

  return { comments, stripped: codeWithoutStrings.join('') };
}

function stripTestBlocks(rustCode) {
  const lines = rustCode.split('\n');
  const kept = [];
  let inTest = false;
  let pendingTest = false;
  let depth = 0;

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    if (!inTest && /^#\[cfg\(test\)\]/.test(trimmed)) {
      pendingTest = true;
      kept.push('');
      continue;
    }
    if (pendingTest) {
      for (const ch of rawLine) {
        if (ch === '{') depth += 1;
        if (ch === '}') depth -= 1;
      }
      if (depth > 0) {
        inTest = true;
        pendingTest = false;
      }
      kept.push('');
      continue;
    }
    if (inTest) {
      for (const ch of rawLine) {
        if (ch === '{') depth += 1;
        if (ch === '}') depth -= 1;
      }
      if (depth <= 0) {
        inTest = false;
        depth = 0;
      }
      kept.push('');
      continue;
    }
    kept.push(rawLine);
  }
  return kept.join('\n');
}

function checkBoundaryViolations(relPath, strippedCode) {
  const issues = [];
  if (relPath.startsWith('crates/vr-pulse-core/')) {
    const forbidden = [
      /\bwindows::/,
      /\bwindows_sys::/,
      /\bvr_pulse_win\b/,
      /\bvr_pulse_app\b/,
      /\bstd::process::Command\b/,
    ];
    for (const pattern of forbidden) {
      if (pattern.test(strippedCode)) {
        issues.push(`${relPath}: Dune core boundary violation (${pattern})`);
      }
    }
  }
  if (relPath.startsWith('crates/vr-pulse-win/')) {
    const forbidden = [
      /\bDirect2D\b/,
      /\bDirectWrite\b/,
      /\bShell_NotifyIcon/,
      /\bvr_pulse_app\b/,
    ];
    for (const pattern of forbidden) {
      if (pattern.test(strippedCode)) {
        issues.push(`${relPath}: Dune win adapter boundary violation (${pattern})`);
      }
    }
  }
  if (relPath.startsWith('crates/vr-pulse-app/')) {
    const forbidden = [
      /\bWlanSetInterface\b/,
      /\bOpenSCManagerW\b/,
      /\bNtSetTimerResolution\b/,
      /\bEnumServicesStatusExW\b/,
      /\bControlService\b/,
      /\bStartServiceW\b/,
      /\bCreateToolhelp32Snapshot\b/,
      /\bTerminateProcess\b/,
      /\bCreateProcessWithTokenW\b/,
      /\bIShellLinkW\b/,
    ];
    for (const pattern of forbidden) {
      if (pattern.test(strippedCode)) {
        issues.push(`${relPath}: Dune UI shell boundary violation (${pattern})`);
      }
    }
  }
  return issues;
}

function readWorkspacePackageVersion() {
  const cargoPath = join(ROOT, 'Cargo.toml');
  if (!existsSync(cargoPath)) {
    return null;
  }
  const lines = readFileSync(cargoPath, 'utf8').split(/\r?\n/);
  let inSection = false;
  for (const line of lines) {
    const trimmed = line.trim();
    if (trimmed.startsWith('[')) {
      inSection = trimmed === '[workspace.package]';
      continue;
    }
    if (!inSection) {
      continue;
    }
    const match = line.match(/^\s*version\s*=\s*"([^"]+)"/);
    if (match) {
      return match[1];
    }
  }
  return null;
}

function readInstallerFallbackVersion() {
  const issPath = join(ROOT, 'installer/vr-pulse.iss');
  if (!existsSync(issPath)) {
    return null;
  }
  const match = readFileSync(issPath, 'utf8').match(/#define\s+MyAppVersion\s+"([^"]+)"/);
  return match ? match[1] : null;
}

const errors = [];

for (const reqFile of REQUIRED_FEATURE_FILES) {
  if (!existsSync(join(ROOT, reqFile))) {
    errors.push(`Missing required pstack feature map: ${reqFile}`);
  }
}

const workspaceVersion = readWorkspacePackageVersion();
const installerVersion = readInstallerFallbackVersion();

if (workspaceVersion === null) {
  errors.push('Version check failed: Cargo.toml has no version under [workspace.package].');
} else if (installerVersion === null) {
  errors.push('Version check failed: installer/vr-pulse.iss has no fallback #define MyAppVersion "x.y.z".');
} else if (workspaceVersion !== installerVersion) {
  errors.push(
    `Version mismatch: Cargo.toml [workspace.package] version is "${workspaceVersion}" but installer/vr-pulse.iss fallback MyAppVersion is "${installerVersion}". Keep both versions equal so packaged builds and updater checks agree.`,
  );
}

const releaseTag = process.env.RELEASE_TAG;
if (releaseTag !== undefined && releaseTag.trim() !== '') {
  if (workspaceVersion === null) {
    errors.push(
      `RELEASE_TAG mismatch: RELEASE_TAG is "${releaseTag}" but Cargo.toml [workspace.package] version is missing. A tag that does not match the binary version makes every installed app offer the same update forever.`,
    );
  } else {
    const expectedTag = `v${workspaceVersion}`;
    if (releaseTag !== expectedTag) {
      errors.push(
        `RELEASE_TAG mismatch: RELEASE_TAG is "${releaseTag}" but Cargo.toml [workspace.package] version is "${workspaceVersion}", expected "${expectedTag}". A tag that does not match the binary version makes every installed app offer the same update forever.`,
      );
    }
  }
}

for (const root of SOURCE_ROOTS) {
  for (const filePath of walkFiles(join(ROOT, root))) {
    const ext = extname(filePath);
    if (ext !== '.rs' && ext !== '.mjs' && ext !== '.js') {
      continue;
    }
    const relPath = relative(ROOT, filePath).replaceAll('\\', '/');
    const source = readFileSync(filePath, 'utf8');
    const isRust = ext === '.rs';
    const { comments, stripped } = scanRustOrJs(source, isRust);

    for (const comment of comments) {
      errors.push(`${relPath}:${comment.line}: forbidden ${comment.kind} comment`);
    }

    if (isRust) {
      const nonTest = stripTestBlocks(stripped);
      const forbiddenRust = [
        { pattern: /\.unwrap\s*\(/, label: '.unwrap()' },
        { pattern: /\.expect\s*\(/, label: '.expect()' },
        { pattern: /\bpanic!\s*\(/, label: 'panic!()' },
        { pattern: /\btodo!\s*\(/, label: 'todo!()' },
        { pattern: /\bunimplemented!\s*\(/, label: 'unimplemented!()' },
        { pattern: /\bdbg!\s*\(/, label: 'dbg!()' },
      ];
      const nonTestLines = nonTest.split('\n');
      nonTestLines.forEach((lineText, idx) => {
        for (const rule of forbiddenRust) {
          if (rule.pattern.test(lineText)) {
            errors.push(`${relPath}:${idx + 1}: forbidden ${rule.label} outside tests`);
          }
        }
      });
      errors.push(...checkBoundaryViolations(relPath, stripped));
    }
  }
}

if (errors.length > 0) {
  for (const err of errors) {
    process.stderr.write(`PSTACK FAIL: ${err}\n`);
  }
  process.exit(1);
}

process.stdout.write('PSTACK OK: zero comments, zero unwrap/expect/panic, Dune boundaries verified.\n');
