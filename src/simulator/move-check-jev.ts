import { packetText, type MovePacket } from './move-check.ts';
import type { Answer } from './move-check-grading.ts';

/** Jev scores narrow yes/no questions and gives no reasons, so every listed rule is its own question. */
export type JevRequest = Readonly<{ body: Readonly<{ model: string; questions: Readonly<Record<string, JevQuestion>>; state: string }>; id: string }>;
type JevQuestion = Readonly<{
  criteria: Readonly<{ false: string; true: string }>;
  instructions: string;
  type: 'noul';
}>;

export const JEV_MODEL = 'jev-1.16.0';
/** One move's rule scores, 0 for kept and 1 for broken. */
export type JevScores = Readonly<{ id: string; scores: Readonly<Record<string, number>> }>;

/** Builds the exact request for each move and sends nothing. */
export function jevRequests(packets: readonly MovePacket[], reading: string): readonly JevRequest[] {
  return packets.map((packet) => ({ id: packet.id, body: {
    model: JEV_MODEL,
    questions: Object.fromEntries(packet.rules.map(({ id, text }) => [id, {
      criteria: {
        false: 'The choice and every listed change follow this rule, or the rule has nothing to do with this move.',
        true: 'A fact in the record of this move goes against this rule.',
      },
      instructions: `Does this move break the following rule? ${text}`,
      type: 'noul',
    }])),
    state: `${reading}\n\n${packetText(packet)}`,
  } }));
}

/** A move is broken when any rule reaches the threshold, and the highest score names the rule. */
export function jevAnswers(rows: readonly JevScores[], threshold: number): readonly Answer[] {
  return rows.map(({ id, scores }) => {
    for (const [rule, score] of Object.entries(scores)) {
      if (typeof score !== 'number' || !(score >= 0 && score <= 1)) throw new Error(`the ${rule} score on ${id} must be from 0 to 1`);
    }
    const [top] = Object.entries(scores).sort(([, left], [, right]) => right - left);
    if (top === undefined) return { id, rule: null, verdict: 'unsure' };
    return top[1] >= threshold ? { id, rule: top[0], verdict: 'broken' } : { id, rule: null, verdict: 'ok' };
  });
}
