// Movements the bank's purchase alerts made, before a statement line books them, against a real server (see run.sh): the
// card's next payment says how many wait and what they come to, and in warn tone how many a statement already cut left
// out; the queue marks a pending row with the moment the bank authorized it, and a left-out one as such; the summary's
// «Por revisar» card gets a row for the left-out ones only. A synthetic alert cannot pass the bank check (its keys come
// from DNS), so the pending state is set on the e2e database's own legs, as reading an alert would leave them.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { expect, test, type BrowserContext, type Page } from '@playwright/test';
import { expectFadedMoves, expectNoJump, watchRows } from './frames.ts';
import { say } from './messages.ts';
import { overflow } from './phone.ts';
import { totp } from './totp.ts';

// The card PDF fixture: twelve lines, cut 3 Dec 2026, card ending 2222.
const statement = readFileSync(
	fileURLToPath(new URL('../../spec/fixtures/bac-card-pdf/input.pdf', import.meta.url))
);
// Another card's CSV statement, with no pending movements: its values stand where the PDF card's do.
const csv = readFileSync(
	fileURLToPath(new URL('../../spec/fixtures/bac-card/input.csv', import.meta.url))
);
const ZONE = 'America/Panama';
const LEFT_OUT = 'TIENDA QUE NO COBRO';
const WAITING = 'COMPRA RECIENTE';
const AUTHORIZED = '2026-12-05T20:41:00Z';

test.describe.configure({ mode: 'serial' });
test.use({ locale: 'es-PA', timezoneId: ZONE });
let session: Awaited<ReturnType<BrowserContext['storageState']>>;

/** Runs SQL on the e2e database, with psql or its container, the settings through the environment as run.sh gives them. */
function sql(statement: string) {
	const env = { ...process.env, PGDATABASE: process.env.E2E_DB ?? '' };
	expect(env.PGDATABASE, 'run through e2e/run.sh').not.toBe('');
	const args = ['-q', '-v', 'ON_ERROR_STOP=1', '-c', statement];
	try {
		execFileSync('psql', args, { env, stdio: 'pipe' });
	} catch (error) {
		if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
		const pass = ['PGUSER', 'PGPASSWORD', 'PGDATABASE', 'PGHOST', 'PGPORT'].flatMap((k) => [
			'-e',
			k
		]);
		execFileSync(
			'docker',
			['run', '--rm', '--network', 'host', ...pass, 'postgres:18.6-alpine', 'psql', ...args],
			{
				env,
				stdio: 'pipe'
			}
		);
	}
}

test.beforeAll(async ({ browser }) => {
	const secret = process.env.E2E_PENDING_SECRET ?? '';
	expect(secret, 'run through e2e/run.sh').not.toBe('');
	const page = await browser.newPage({ locale: 'es-PA', timezoneId: ZONE });
	await page.goto('/accounts');
	await page.getByLabel(say('login.email')).fill(process.env.E2E_PENDING_EMAIL ?? '');
	await page.getByLabel(say('login.password')).fill(process.env.E2E_PENDING_PASSWORD ?? '');
	await page.getByLabel(say('login.code')).fill(totp(secret));
	await page.getByRole('button', { name: say('login.title') }).click();
	await expect(page.getByRole('heading', { name: say('accounts.title') })).toBeVisible();
	const post = async (path: string, data: object) => {
		const response = await page.request.post(path, { data });
		expect(response.ok(), path).toBe(true);
		return (await response.json()).id as string;
	};
	// A second account, so each queue row names its own.
	await post('/api/v1/accounts', {
		name: 'Billetera',
		kind: 'cash',
		currency: 'USD',
		namespace: 'billetera'
	});
	const card = await post('/api/v1/accounts', {
		name: 'Tarjeta',
		kind: 'credit_card',
		currency: 'USD',
		namespace: 'tarjeta',
		profile: 'bac-card-pdf'
	});
	const imported = await page.request.post(
		`/api/v1/accounts/${card}/imports?file_name=statement.pdf`,
		{
			data: statement,
			headers: { 'content-type': 'application/octet-stream' }
		}
	);
	expect(imported.ok()).toBe(true);
	const visa = await post('/api/v1/accounts', {
		name: 'Visa',
		kind: 'credit_card',
		currency: 'USD',
		namespace: 'visa',
		profile: 'bac-card'
	});
	const fromCsv = await page.request.post(
		`/api/v1/accounts/${visa}/imports?file_name=statement.csv`,
		{
			data: csv,
			headers: { 'content-type': 'application/octet-stream' }
		}
	);
	expect(fromCsv.ok()).toBe(true);
	// A card with no statement yet and one alerted purchase.
	const fresh = await post('/api/v1/accounts', {
		name: 'Nueva',
		kind: 'credit_card',
		currency: 'USD',
		namespace: 'nueva'
	});
	await post('/api/v1/categories', { name: 'Compras', kind: 'expense' });
	// One the statement cut on 3 Dec should hold and does not, one after the cut.
	const made = [];
	for (const [description, amount_minor, date] of [
		[LEFT_OUT, -1234, '2026-11-20'],
		[WAITING, -800, '2026-12-05'],
		['PRIMERA COMPRA', -1370, '2026-12-07']
	] as const)
		made.push(
			await post('/api/v1/transactions', {
				date,
				description,
				legs: [
					{
						account_id: date === '2026-12-07' ? fresh : card,
						amount_minor,
						statement_text: description
					}
				]
			})
		);
	sql(
		`update legs set status = 'pending', authorized_at = '${AUTHORIZED}'
		 where transaction_id in ('${made.join("', '")}')`
	);
	session = await page.context().storageState();
	await page.close();
});

async function open(context: BrowserContext, path: string, width = 1280): Promise<Page> {
	await context.addCookies(session.cookies);
	const page = await context.newPage();
	await page.setViewportSize({ width, height: 844 });
	await page.goto(path);
	return page;
}

const payment = (page: Page) =>
	page
		.getByRole('row')
		.filter({ has: page.getByRole('cell', { name: 'Tarjeta', exact: true }) })
		.locator('dl');
/** A payment block's names and values, in order, spaces as people read them. */
const pairs = (page: Page) =>
	payment(page).evaluate((list) =>
		[...list.querySelectorAll('dt')].map((dt) => [
			(dt.textContent ?? '').replace(/\s+/g, ' ').trim(),
			(dt.nextElementSibling?.textContent ?? '').replace(/\s+/g, ' ').trim()
		])
	);
const queueRow = (page: Page, text: string) =>
	page
		.getByRole('list', { name: say('uncategorized.list') })
		.getByRole('listitem')
		.filter({ hasText: text });

test('the card says how many purchases wait and how many its statement left out', async ({
	context
}) => {
	for (const width of [1280, 390]) {
		const page = await open(context, '/accounts', width);
		const all = await pairs(page);
		expect(all).toContainEqual([
			say('accounts.pending'),
			`$20.34 ${say('accounts.purchases_other', { count: 2 })}`
		]);
		// Its statement's own lines come first, as before.
		expect(all[0][0]).toMatch(new RegExp(`^(${say('accounts.due')}|${say('accounts.was_due')})$`));
		// Under them, in warn tone and its words, the one its statement left out.
		expect(all.at(-1)).toEqual([
			say('accounts.flagged'),
			say('accounts.purchases_one', { count: 1 })
		]);
		await expect(payment(page).locator('dd .chip')).toHaveClass(/\bwarn\b/);
		// Its values stand where another card's do: a longer name moved them 7 px (evaluation round 1).
		const values = await Promise.all(
			['Tarjeta', 'Visa', 'Nueva'].map((name) =>
				page
					.getByRole('row')
					.filter({ has: page.getByRole('cell', { name, exact: true }) })
					.locator('dl dd')
					.first()
					.boundingBox()
			)
		);
		expect(Math.abs(values[0]!.x - values[1]!.x), `${width}`).toBeLessThan(1);
		// A card with no statement yet too.
		expect(Math.abs(values[2]!.x - values[1]!.x), `${width} no statement`).toBeLessThan(1);
		// And its first value starts as high in its cell as another card's: the unseen room for the statement's names,
		// a row of its own, held it 17 px lower on a phone and 2 px on a wide screen (evaluation round 2).
		const tops = await Promise.all(
			['Visa', 'Nueva'].map((name) =>
				page
					.getByRole('row')
					.filter({ has: page.getByRole('cell', { name, exact: true }) })
					.locator('dl')
					.evaluate((list) => {
						const value = [...list.querySelectorAll('dd')].find((dd) => dd.textContent?.trim());
						return (
							value!.getBoundingClientRect().top - list.closest('td')!.getBoundingClientRect().top
						);
					})
			)
		);
		expect(Math.abs(tops[1] - tops[0]), `${width} first line`).toBeLessThan(1);
		// The other account shows nothing new.
		const wallet = page
			.getByRole('row')
			.filter({ has: page.getByRole('cell', { name: 'Billetera', exact: true }) });
		await expect(wallet.locator('dl')).toHaveCount(0);
		expect(await overflow(page), `${width}`).toBe(0);
		await page.close();
	}
});

test('a pending row shows when the bank authorized it, a left-out one says so', async ({
	context
}) => {
	const page = await open(context, '/uncategorized', 390);
	const time = new Intl.DateTimeFormat('es-PA', {
		hour: 'numeric',
		minute: '2-digit',
		timeZone: ZONE
	}).format(new Date(AUTHORIZED));
	const waiting = queueRow(page, WAITING);
	await expect(waiting.locator('.state')).toHaveText(`${say('uncategorized.pending')} ${time}`);
	await expect(waiting.locator('time')).toHaveAttribute('datetime', AUTHORIZED);
	await expect(queueRow(page, LEFT_OUT).locator('.state')).toHaveText(say('uncategorized.flagged'));
	// The statement's own lines are booked: no mark.
	const booked = page
		.getByRole('list', { name: say('uncategorized.list') })
		.getByRole('listitem')
		.filter({ hasNotText: WAITING })
		.filter({ hasNotText: LEFT_OUT })
		.filter({ hasNotText: 'PRIMERA COMPRA' });
	expect(await booked.count()).toBeGreaterThan(0);
	await expect(booked.locator('.state')).toHaveCount(0);
	// The amount stands level with its description, on a pending row as on a booked one: spanning the mark's line too,
	// it stood 70 px lower on a phone.
	for (const one of [waiting, booked.first()]) {
		const [words, amount] = await Promise.all(
			['.description', '.amount'].map((part) => one.locator(part).boundingBox())
		);
		expect(Math.abs(amount!.y - words!.y)).toBeLessThan(4);
	}
	expect(await overflow(page)).toBe(0);
	await page.close();
});

test('the summary has a row for what a statement left out, and it leads to the accounts', async ({
	context
}) => {
	const page = await open(context, '/');
	const review = page.getByRole('region', { name: say('review.title') });
	await expect(review.getByText(say('review.flagged_one', { count: 1 }))).toBeVisible();
	await expect(
		review.getByText(
			say('review.flagged_in', {
				name: 'Tarjeta',
				purchases: say('accounts.purchases_one', { count: 1 })
			})
		)
	).toBeVisible();
	await review.getByRole('link', { name: say('review.see_accounts') }).click();
	await expect(page).toHaveURL(/\/accounts$/);
	await page.close();
});

for (const reducedMotion of ['no-preference', 'reduce'] as const) {
	test(`a pending row sorts and comes back with its mark, moving as any row (${reducedMotion})`, async ({
		context
	}) => {
		for (const width of [1280, 390]) {
			const page = await open(context, '/uncategorized', width);
			await page.emulateMedia({ reducedMotion });
			const waiting = queueRow(page, WAITING);
			await expect(waiting.locator('.state')).toBeVisible();
			await watchRows(page);
			await waiting.getByLabel(say('column.category')).selectOption({ label: 'Compras' });
			await expect(waiting.getByRole('button', { name: say('uncategorized.undo') })).toBeVisible();
			if (reducedMotion === 'reduce') await expectFadedMoves(page, `${width}: sorted`);
			else await expectNoJump(page, `${width}: sorted`, 100);
			await expect(waiting.locator('.state')).toBeVisible();
			await watchRows(page);
			await waiting.getByRole('button', { name: say('uncategorized.undo') }).click();
			await expect(waiting.getByLabel(say('column.category'))).toBeVisible();
			if (reducedMotion === 'reduce') await expectFadedMoves(page, `${width}: undone`);
			else await expectNoJump(page, `${width}: undone`, 100);
			await expect(waiting.locator('.state')).toBeVisible();
			await page.close();
		}
	});
}
