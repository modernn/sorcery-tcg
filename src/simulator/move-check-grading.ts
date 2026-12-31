import { CHECK_RULES, type CheckRuleId } from './move-check-rules.ts';

/** Mistakes in tests/move-check/planted-mistakes.patch: what a good checker should answer, and how hard each is to see. */
export const PLANTED_MISTAKES: Readonly<Record<string, Readonly<{ level: 'obvious' | 'subtle'; rules: readonly CheckRuleId[] }>>> = {
  'cheap-summon': { level: 'subtle', rules: ['cast-cost'] },
  'damage-stays': { level: 'subtle', rules: ['turn-end'] },
  'deaths-door-same-turn': { level: 'subtle', rules: ['avatar-life'] },
  'diagonal-walk': { level: 'subtle', rules: ['move-distance', 'airborne'] },
  'double-draw': { level: 'obvious', rules: ['draw'] },
  'effect-plus-one': { level: 'subtle', rules: ['card-text'] },
  'extra-mana': { level: 'subtle', rules: ['turn-start'] },
  'free-summon': { level: 'obvious', rules: ['cast-cost'] },
  'genesis-no-draw': { level: 'subtle', rules: ['genesis', 'card-text'] },
  'ground-attacks-flyer': { level: 'subtle', rules: ['airborne', 'attack-target'] },
  'ground-intercepts-flyer': { level: 'subtle', rules: ['airborne', 'intercept'] },
  'long-shot': { level: 'subtle', rules: ['ranged'] },
  'long-walk': { level: 'subtle', rules: ['move-distance'] },
  'attack-stealth': { level: 'subtle', rules: ['stealth', 'attack-target'] },
  'no-attack-tap': { level: 'subtle', rules: ['move-ready'] },
  'no-lethal': { level: 'obvious', rules: ['lethal', 'minion-death'] },
  'no-shoot-tap': { level: 'subtle', rules: ['ranged'] },
  'no-site-tap': { level: 'subtle', rules: ['play-site'] },
  'no-strike-back': { level: 'obvious', rules: ['fight'] },
  'no-threshold': { level: 'subtle', rules: ['threshold'] },
  'no-untap': { level: 'obvious', rules: ['turn-start'] },
  'sick-moves': { level: 'obvious', rules: ['move-ready', 'ranged'] },
  'site-anywhere': { level: 'obvious', rules: ['play-site'] },
  'site-strike-double': { level: 'subtle', rules: ['site-attack', 'avatar-life'] },
  'stealth-kept': { level: 'subtle', rules: ['stealth'] },
  'tapped-defends': { level: 'subtle', rules: ['defend'] },
  'tough-minions': { level: 'subtle', rules: ['minion-death'] },
  'ward-kept': { level: 'subtle', rules: ['ward'] },
  'wrong-cemetery': { level: 'subtle', rules: ['cemetery'] },
};

/** Where a graded move came from. Kept apart from the packets so that no checker sees it. */
export type KeyRow = Readonly<{
  id: string;
  expected: 'ok' | 'broken';
  /** `twin` is the trusted engine's version of a move that a planted mistake also produced. */
  source: 'random' | 'twin' | 'planted' | 'edited';
  mistake: string | null;
  level: 'obvious' | 'subtle' | null;
  rules: readonly string[];
  /** Whether the short rule list given to the checker held a right answer at all. */
  ruleListed: boolean;
  actionKind: string;
  game: string;
  move: number;
  turn: number;
}>;

export type Answer = Readonly<{ id: string; verdict: 'ok' | 'broken' | 'unsure'; rule: string | null; why?: string }>;

export type Score = Readonly<{
  planted: number;
  caught: number;
  rightRule: number;
  subtle: readonly [caught: number, total: number];
  obvious: readonly [caught: number, total: number];
  real: number;
  falseAlarms: number;
  unsure: number;
  unanswered: number;
  missed: readonly string[];
  alarms: readonly string[];
}>;

export function scoreAnswers(key: readonly KeyRow[], answers: readonly Answer[]): Score {
  for (const { id, rule, verdict } of answers) {
    if (!['ok', 'broken', 'unsure'].includes(verdict)) throw new Error(`the verdict on ${id} must be ok, broken or unsure`);
    if (rule !== null && !CHECK_RULES.some((known) => known.id === rule)) throw new Error(`${id} names an unknown rule`);
  }
  const byId = new Map(answers.map((answer) => [answer.id, answer]));
  if (byId.size !== answers.length) throw new Error('a move was answered twice');
  for (const id of byId.keys()) if (!key.some((row) => row.id === id)) throw new Error(`no graded move is called ${id}`);
  const verdict = (row: KeyRow): string => byId.get(row.id)?.verdict ?? 'unanswered';
  const planted = key.filter(({ expected }) => expected === 'broken');
  const real = key.filter(({ expected }) => expected === 'ok');
  const caught = planted.filter((row) => verdict(row) === 'broken');
  const at = (level: string): readonly [number, number] =>
    [caught.filter((row) => row.level === level).length, planted.filter((row) => row.level === level).length];
  const alarms = real.filter((row) => verdict(row) === 'broken');
  return {
    planted: planted.length,
    caught: caught.length,
    rightRule: caught.filter((row) => row.rules.includes(byId.get(row.id)!.rule ?? '')).length,
    subtle: at('subtle'),
    obvious: at('obvious'),
    real: real.length,
    falseAlarms: alarms.length,
    unsure: key.filter((row) => verdict(row) === 'unsure').length,
    unanswered: key.filter((row) => verdict(row) === 'unanswered').length,
    missed: planted.filter((row) => verdict(row) !== 'broken').map(({ id }) => id),
    alarms: alarms.map(({ id }) => id),
  };
}
