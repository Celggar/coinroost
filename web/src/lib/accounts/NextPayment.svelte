<script lang="ts">
	// A card account's next payment, from its latest statement: when it is due, the minimum and the payment that clears
	// it, and the statement's cut date. A due date already gone by reads as past, so it is never taken for the next one.
	// Short names beside their values: a value never breaks, so a narrow column never parts a name from its amount
	// (evaluation round 2 at 1024 px).
	import type { Schemas } from '#lib/api/client.ts';
	import { money, today, wholeDay } from '#lib/format.ts';
	import { t } from '#lib/i18n.svelte.ts';

	let { statement }: { statement: Schemas['CardStatement'] } = $props();

	const due = $derived(statement.minimum_due_on ?? statement.cash_due_on ?? null);
	// Today where the person is: in Panama after 7 p.m. the UTC date is already tomorrow.
	const past = $derived(due !== null && due < today());
	const amount = (minor: number) => money(minor, statement.currency);
</script>

<dl class="payment" class:past data-payment={past ? 'past' : 'next'}>
	{#if due}
		<dt>{t(past ? 'accounts.was_due' : 'accounts.due')}</dt>
		<dd class="due">{wholeDay(due)}</dd>
	{/if}
	{#if statement.minimum_minor != null}
		<dt>{t('accounts.minimum')}</dt>
		<dd>{amount(statement.minimum_minor)}</dd>
	{/if}
	{#if statement.cash_minor != null}
		<dt>{t('accounts.in_full')}</dt>
		<dd>{amount(statement.cash_minor)}</dd>
	{/if}
	<dt>{t('accounts.cut')}</dt>
	<dd>{wholeDay(statement.cut_on)}</dd>
</dl>

<style>
	.payment {
		display: grid;
		grid-template-columns: auto auto;
		justify-content: start;
		align-items: baseline;
		column-gap: var(--space-sm);
		row-gap: 2px;
	}
	dt {
		color: var(--muted);
		font-size: var(--text-sm);
		white-space: nowrap;
	}
	dd {
		margin: 0;
		white-space: nowrap;
		font-variant-numeric: tabular-nums;
	}
	.due {
		font-weight: 600;
	}
	/* Gone by: it says so in words, and the whole block steps back so the eye does not take it for what is next. */
	.past dd {
		color: var(--muted);
		font-weight: 400;
	}
</style>
