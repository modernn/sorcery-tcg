import { syncPrivateCardTracker, writeTrackerExport } from '../catalog/card-tracker.ts';
import { checkBindingsCatalog, rebuildBindingsCatalog } from '../catalog/bindings-catalog.ts';
import { auditCardReadiness } from '../catalog/card-readiness.ts';

const mode = process.argv[2];

if (mode === 'audit') {
  if (process.argv.length > 4) throw new Error('usage: cards:tracker-audit [authority-relative-packet-path]');
  console.log(JSON.stringify(await auditCardReadiness(process.cwd(), process.argv[3] ?? 'catalog/readiness-packet.json'), null, 2));
} else if (mode === 'sync') {
  const result = await syncPrivateCardTracker(process.cwd());
  console.log(JSON.stringify({
    cards: result.cardCount,
    codexEntries: result.codexEntryCount,
    groups: result.groupCount,
    requirements: result.requirementCount,
    sourceReviewCandidates: result.sourceReviewCandidateCount,
    sourceReviewed: result.sourceReviewedCount,
    currentlyBound: result.boundCount,
    databasePath: result.databasePath,
    authorityHash: result.authorityHash,
    revisionId: result.revisionId,
    feedHash: result.feedHash,
    engineHash: result.engineHash,
  }));
} else if (mode === 'catalog' && (process.argv.length === 3 || (process.argv.length === 4 && process.argv[3] === '--check'))) {
  const check = process.argv[3] === '--check';
  const state = await (check ? checkBindingsCatalog() : rebuildBindingsCatalog());
  console.log(JSON.stringify(state));
  if (!state.catalogCurrent || !state.feedPinsCatalog) {
    console.error(`${state.catalogCurrent ? 'The tracker feed names an older catalog' : 'The binding catalog is out of date with the reviewed data'}. Run pnpm cards:bindings-catalog.`);
    process.exitCode = 1;
  }
} else if (mode === 'export-json' || mode === 'export-csv') {
  const path = await writeTrackerExport(process.cwd(), mode === 'export-json' ? 'json' : 'csv');
  console.log(path);
} else {
  throw new Error('usage: cards:bindings-catalog [--check] | cards:tracker-sync | cards:tracker-export-json | cards:tracker-export-csv | cards:tracker-audit [authority-relative-packet-path]');
}
