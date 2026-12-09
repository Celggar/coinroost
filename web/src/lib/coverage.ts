// How an account's delay reads, the same on the coverage page and the import page: a word and its tone, never colour
// alone.
import type { Schemas } from '#lib/api/client.ts';
import { t, type Key } from '#lib/i18n.svelte.ts';

export const tones: Record<Schemas['Delay'], string> = {
	late: 'bad',
	warning: 'warn',
	no_data: 'none',
	up_to_date: 'ok'
};

const delayKeys = {
	late: 'delay.late',
	warning: 'delay.warning',
	no_data: 'delay.no_data',
	up_to_date: 'delay.up_to_date'
} satisfies Record<Schemas['Delay'], Key>;

export const delayName = (delay: Schemas['Delay']) => t(delayKeys[delay]);
