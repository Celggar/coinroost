<script lang="ts">
	// A card account's next payment, from its latest statement: when it is due, the minimum and the payment that clears
	// it, and the statement's cut date. A due date already gone by reads as past, so it is never taken for the next one.
	import type { Schemas } from '#lib/api/client.ts';
	import { money, today, wholeDay } from '#lib/format.ts';
	import { t } from '#lib/i18n.svelte.ts';

	let { statement }: { statement: Schemas['CardStatement'] } = $props();

	const due = $derived(statement.minimum_due_on ?? statement.cash_due_on ?? null);
	// Today where the person is: in Panama after 7 p.m. the UTC date is already tomorrow.
	const past = $derived(due !== null && due < today());
	// Each payment on its own line, its amount held to its name: no separator a wrapping line could leave alone.
	const payments = $derived(
		[
			statement.minimum_minor == null
				? null
				: t('accounts.minimum', { amount: money(statement.minimum_minor, statement.currency) }),
			statement.cash_minor == null
				? null
				: t('accounts.in_full', { amount: money(statement.cash_minor, statement.currency) })
		].filter((line): line is string => line !== null)
	);
</script>

<div class="payment" class:past data-payment={past ? 'past' : 'next'}>
	{#if due}
		<span class="due"
			>{t(past ? 'accounts.was_due_on' : 'accounts.due_on', { date: wholeDay(due) })}</span
		>
	{/if}
	{#each payments as line (line)}
		<span>{line}</span>
	{/each}
	<span class="cut">{t('accounts.cut_on', { date: wholeDay(statement.cut_on) })}</span>
</div>

<style>
	.payment {
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	.due {
		font-weight: 600;
	}
	.cut {
		color: var(--muted);
		font-size: var(--text-sm);
	}
	/* Gone by: it says so in words, and the whole block steps back so the eye does not take it for what is next. */
	.past,
	.past .due {
		color: var(--muted);
		font-weight: 400;
	}
</style>
