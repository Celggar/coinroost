<script module lang="ts">
	import type { Schemas } from '#lib/api/client.ts';

	/**
	 * Whether an import has something to say about the bank's own fields. The card then says what the import did in
	 * full, where it happened, so the page's notice only tells screen readers (`announce`): on a wide screen it sat
	 * bottom-right over these lines, until the next action (evaluation of b176bcb).
	 */
	export function saysMore(report: Schemas['ImportReport']): boolean {
		return Boolean(report.batch.filled || report.batch.conflicts || report.chain);
	}
</script>

<script lang="ts">
	// What an import did with what the bank prints besides the amounts: the transactions it filled in, the values it
	// kept, and whether the running balances leave a transaction out (the file is imported all the same). It sits last
	// in the file's card, under the line that says the file is imported (`after`), so nothing above it moves as it
	// rises in; it rises with that line, once the import button has faded, and the page then shows both whole.
	import { day } from '#lib/format.ts';
	import { plural, t } from '#lib/i18n.svelte.ts';
	import { FADED, rise } from '#lib/motion.ts';
	import { inView, showWhole } from '#lib/ui/landing.ts';

	let {
		report,
		firstDate,
		after
	}: {
		report: Schemas['ImportReport'] | null;
		firstDate?: string | null;
		after?: HTMLElement;
	} = $props();

	const chain = $derived(report?.chain ?? null);
	/** Nothing before the import, nor for a file without the bank's fields. */
	const said = $derived(Boolean(report && saysMore(report)));
	/**
	 * Once risen, the page shows the line and the block whole, but only when the block does not show already: moving a
	 * block that showed by its 16 px of breathing room dimmed the whole page under reduced motion (evaluation of e11db69).
	 */
	function land(block: HTMLElement) {
		if (!inView(block)) void showWhole(after ?? block, block);
	}
	/** The first places it breaks; the rest are counted. */
	const shownBreaks = $derived(chain ? chain.breaks.slice(0, 5) : []);
	const chainBroken = $derived(
		Boolean(chain && (chain.breaks.length || chain.account_join === 'break'))
	);
</script>

{#if report && said}
	<div
		class="bank"
		in:rise={{ delay: FADED, wait: FADED }}
		onintroend={(event) => land(event.currentTarget)}
	>
		{#if report.batch.filled}
			<p class="hint">
				{plural(report.batch.filled, 'file.filled_one', 'file.filled_other')}
			</p>
		{/if}
		{#if report.batch.conflicts}
			<p class="hint">
				{plural(report.batch.conflicts, 'file.conflicts_one', 'file.conflicts_other')}
			</p>
		{/if}
		{#if chain && chainBroken}
			<div class="notice warn" role="status">
				<p>{t('file.chain_warn')}</p>
				<ul>
					{#if chain.account_join === 'break' && firstDate}
						<li>{t('file.chain_before', { date: day(firstDate) })}</li>
					{/if}
					{#each shownBreaks as gap, i (i)}
						<li>
							{t('file.chain_between', { older: day(gap.older), newer: day(gap.newer) })}
						</li>
					{/each}
					{#if chain.breaks.length > shownBreaks.length}
						<li>
							{plural(
								chain.breaks.length - shownBreaks.length,
								'file.chain_more_one',
								'file.chain_more_other'
							)}
						</li>
					{/if}
				</ul>
			</div>
		{:else if chain}
			<p class="hint">
				{t(chain.account_join === 'continues' ? 'file.chain_ok_joined' : 'file.chain_ok')}
			</p>
		{/if}
	</div>
{/if}

<style>
	.bank {
		display: grid;
		gap: var(--space-sm);
	}
	ul {
		margin: var(--space-xs) 0 0;
		padding-left: var(--space-xl);
	}
	.notice p {
		margin: 0;
	}
</style>
