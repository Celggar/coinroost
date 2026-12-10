<script lang="ts">
	// What to download from the bank, and from when: the accounts with a bank file (cash has none to import), the most
	// behind first as the API orders them, each with the date its next statement starts, from the answer the Cuentas badge
	// counts. A new answer (a confirmed import) replaces
	// the card behind one fade, its room gliding, so the drop zone and the files under it move with it, never in a frame.
	import { tick, untrack } from 'svelte';
	import { prefersReducedMotion } from 'svelte/motion';
	import type { Schemas } from '#lib/api/client.ts';
	import { delayName, tones } from '#lib/coverage.ts';
	import { day } from '#lib/format.ts';
	import { plural, t, tag } from '#lib/i18n.svelte.ts';
	import { fadeThrough } from '#lib/motion.ts';
	import { coverage } from '#lib/nav/counts.svelte.ts';
	import { glideRoom } from '#lib/ui/hold-room.ts';

	/** Accounts a phone shows: nine long names took the drop zone out of its first screen (round 1, 850 px of 844). */
	const PHONE_ROWS = 9;

	let { accounts }: { accounts: Schemas['Account'][] } = $props();

	const importable = $derived(new Set(accounts.filter((a) => a.profile).map((a) => a.id)));
	const answer = $derived(coverage.items?.filter((i) => importable.has(i.account_id)) ?? null);
	// The answer as it stood when the card opened, then each new one, behind the fade.
	let shown = $state(untrack(() => answer));
	let box = $state<HTMLElement>();
	let changing = Promise.resolve();
	$effect(() => {
		const next = answer;
		if (JSON.stringify(next) === JSON.stringify(untrack(() => shown))) return;
		changing = changing.then(() => replace(next));
	});

	/** What follows the card in the page's column: the drop zone and the files. */
	function followers(node: HTMLElement): HTMLElement[] {
		const out: HTMLElement[] = [];
		for (let next = node.nextElementSibling; next; next = next.nextElementSibling) {
			if (next instanceof HTMLElement) out.push(next);
		}
		return out;
	}

	/** The new answer behind one fade of the whole card, its room gliding to the new height. Where nothing may slide, what
	 * follows fades out with it and comes back at its new place: alone, it went from shown to hidden in one frame and its
	 * card's edge jumped 109 px (round 1). */
	async function replace(next: typeof shown) {
		const fit = box;
		if (!fit) {
			shown = next;
			return;
		}
		const along = prefersReducedMotion.current ? followers(fit) : [];
		await fadeThrough([fit, ...along], async () => {
			const room = fit.offsetHeight;
			fit.style.minHeight = `${room}px`;
			shown = next;
			await tick();
			const content = fit.firstElementChild;
			const height = content instanceof HTMLElement ? content.offsetHeight : room;
			// The glide holds the height while it runs and leaves it to the content after, so the card keeps following its
			// lines when the window changes. A box that followed its content on its own faded what follows in a second time
			// under reduced motion, after this fade, and hid it again for 100 ms (round 2 e2e).
			glideRoom(fit, room, height);
			fit.style.minHeight = '';
		});
	}

	type Item = Schemas['AccountCoverage'];
	type Group = { delay: Schemas['Delay']; items: { item: Item; n: number }[] };

	/** The accounts under their state, in the API's order (most behind first), each numbered for the phone's limit. Every
	 * one has a line: an account up to date still needs its date to download from (his #504). Accounts as far behind as
	 * each other go by name as people read numbers, «Ahorro 2» before «Ahorro 10», as the «Al día» line did. */
	const groups = $derived.by(() => {
		const names = new Intl.Collator(tag(), { numeric: true });
		const out: Group[] = [];
		for (const item of shown ?? []) {
			const last = out.at(-1);
			if (last?.delay === item.delay) last.items.push({ item, n: 0 });
			else out.push({ delay: item.delay, items: [{ item, n: 0 }] });
		}
		let n = 0;
		for (const group of out) {
			group.items.sort(
				(a, b) =>
					(b.item.days_since ?? -1) - (a.item.days_since ?? -1) ||
					names.compare(a.item.name, b.item.name)
			);
			for (const line of group.items) line.n = n++;
		}
		return out;
	});
	const count = $derived(shown?.length ?? 0);

	const from = (item: Item) =>
		item.export_from
			? t('import.coverage_from', { date: day(item.export_from) })
			: t('import.coverage_from_start');
</script>

<!-- The card's box: its room glides when an answer replaces another. -->
<div class="fit" bind:this={box}>
	<section class="card coverage" aria-labelledby="coverage-title">
		<div class="head">
			<h2 id="coverage-title">{t('import.coverage_title')}</h2>
			<a href="/coverage">{t('import.coverage_all')}</a>
		</div>
		{#if shown === null}
			<p class="hint">{t('coverage.failed')}</p>
		{:else if count}
			<p class="hint">{t('import.coverage_hint')}</p>
			<!-- One grid for every group, so the chips make one column and the names and dates start on one edge each. -->
			<div class="table">
				{#each groups as group (group.delay)}
					<div class="group" class:extra={group.items[0].n >= PHONE_ROWS}>
						<span class="chip {tones[group.delay]}">{delayName(group.delay)}</span>
						<ul class="rows" aria-label={delayName(group.delay)}>
							{#each group.items as { item, n } (item.account_id)}
								<li class="row" class:extra={n >= PHONE_ROWS}>
									<span class="name">{item.name}</span>
									<span class="from">{from(item)}</span>
								</li>
							{/each}
						</ul>
					</div>
				{/each}
				{#if count > PHONE_ROWS}
					<p class="more hint">
						{plural(count - PHONE_ROWS, 'import.coverage_more_one', 'import.coverage_more_other')}
					</p>
				{/if}
			</div>
		{/if}
	</section>
</div>

<style>
	.coverage {
		gap: var(--space-md);
	}
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		column-gap: var(--space-md);
	}
	h2 {
		margin: 0;
	}
	/* A link on its own, not inside running text: a finger's 44 px, as the app's buttons (it stood 24 px tall). */
	.head a {
		display: inline-flex;
		align-items: center;
		min-height: 44px;
	}
	p {
		margin: 0;
	}
	/* Three columns: the state, the name, the date. A group's chip sits beside its first line; its other lines leave the
	   first column empty, so the names and the dates each start on one edge. The date follows the longest name, not the
	   card's far edge: at 1440 px a name and its date stood 500 px apart. */
	.table {
		display: grid;
		grid-template-columns: max-content minmax(0, max-content) max-content;
		column-gap: var(--space-md);
		row-gap: var(--space-sm);
		align-items: baseline;
	}
	.group {
		display: grid;
		grid-column: 1 / -1;
		grid-template-columns: subgrid;
		align-items: baseline;
	}
	.group .chip {
		justify-self: start;
	}
	.rows {
		display: grid;
		grid-column: 2 / -1;
		grid-template-columns: subgrid;
		row-gap: var(--space-sm);
		margin: 0;
		padding: 0;
		list-style: none;
	}
	.row {
		display: grid;
		grid-column: 1 / -1;
		grid-template-columns: subgrid;
		align-items: baseline;
	}
	/* A long name splits into even lines: «pretty» still left «emergencias» alone on a phone's last line. */
	.name {
		text-wrap: balance;
	}
	/* The date is what he came for (#504): the text's own colour, its figures aligned, never split. */
	.from {
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	.more {
		display: none;
		grid-column: 1 / -1;
	}
	/* A phone has no room for three columns: each chip heads its group on a line of its own, and each account is one line,
	   its name cut with «…» before its date is. Past the first accounts a line counts the rest, so the drop zone starts in
	   the first screen. */
	@media (max-width: 560px) {
		.table {
			grid-template-columns: minmax(0, 1fr) max-content;
			row-gap: var(--space-xs);
		}
		.group {
			row-gap: var(--space-xs);
		}
		.group .chip {
			grid-column: 1 / -1;
		}
		.rows {
			grid-column: 1 / -1;
			row-gap: var(--space-xs);
		}
		.name {
			overflow: hidden;
			text-overflow: ellipsis;
			white-space: nowrap;
		}
		.row.extra,
		.group.extra {
			display: none;
		}
		.more {
			display: block;
		}
	}
</style>
