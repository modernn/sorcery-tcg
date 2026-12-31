import { syncPrivateCardTracker, writeTrackerExport } from '../catalog/card-tracker.ts';
import { AuthorityValidationError, publicDiagnostics } from '../authority/schemas.ts';
import { checkBindingsCatalog, rebuildBindingsCatalog, TrackerError } from '../catalog/bindings-catalog.ts';
import { auditCardReadiness } from '../catalog/card-readiness.ts';

const mode = process.argv[2];

/** Loader errors can quote private card data, so only messages known to be fixed text are printed. */
async function withPublicErrors(run: () => Promise<void>): Promise<void> {
  try {
    await run();
  } catch (error: unknown) {
    process.exitCode = 1;
    if (error instanceof TrackerError) console.error(error.message);
    else if (error instanceof AuthorityValidationError) {
      for (const diagnostic of publicDiagnostics(error.diagnostics)) console.error(JSON.stringify(diagnostic));
    } else console.error('private tracker input was rejected; the details are withheld because they can quote card data');
  }
}

if (mode === 'audit') {
  if (process.argv.length > 4) throw new Error('usage: cards:tracker-audit [authority-relative-packet-path]');
  console.log(JSON.stringify(await auditCardReadiness(process.cwd(), process.argv[3] ?? 'catalog/readiness-packet.json'), null, 2));
} else if (mode === 'sync') {
  await withPublicErrors(async () => {
    const result = await syncPrivateCardTracker(process.cwd());
    console.log(JSON.stringify({
      cards: result.cardCount,
      codexEntries: result.codexEntryCount,
      groups: result.groupCount,
      requirements: result.requirementCount,
      sourceReviewCandidates: result.sourceReviewCandidateCount,
      sourceReviewed: result.sourceReviewedCount,
      currentlyBound: result.boundCount,
    }));
  });
} else if (mode === 'catalog' && (process.argv.length === 3 || (process.argv.length === 4 && process.argv[3] === '--check'))) {
  await withPublicErrors(async () => {
    const check = process.argv[3] === '--check';
    const state = await (check ? checkBindingsCatalog() : rebuildBindingsCatalog());
    console.log(JSON.stringify({
      boundCards: state.boundCardCount,
      catalogCurrent: state.catalogCurrent,
      feedPinsCatalog: state.feedPinsCatalog,
      keptCopies: 'previous' in state ? (state.previous as readonly string[]).length : 0,
    }));
    if (!state.catalogCurrent || !state.feedPinsCatalog) {
      console.error(`${state.catalogCurrent ? 'The tracker feed names an older catalog' : 'The binding catalog is out of date with the reviewed data'}. Run pnpm cards:bindings-catalog.`);
      process.exitCode = 1;
    }
  });
} else if (mode === 'export-json' || mode === 'export-csv') {
  const path = await writeTrackerExport(process.cwd(), mode === 'export-json' ? 'json' : 'csv');
  console.log(path);
} else {
  throw new Error('usage: cards:bindings-catalog [--check] | cards:tracker-sync | cards:tracker-export-json | cards:tracker-export-csv | cards:tracker-audit [authority-relative-packet-path]');
}
