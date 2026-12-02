// A card's next payment on the Accounts page, from the statement its file brought, against a real server (see run.sh):
// before the due date it reads as what is next, after it as gone by; an account without a statement shows nothing new.
// Its own user, and a clock pinned to the fixture's May 2026.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { expect, test, type BrowserContext, type Page } from '@playwright/test';
import { say } from './messages.ts';
import { overflow } from './phone.ts';
import { totp } from './totp.ts';

const card = readFileSync(
	fileURLToPath(new URL('../../spec/fixtures/bac-card/input.csv', import.meta.url))
);

test.describe.configure({ mode: 'serial' });
test.use({ locale: 'es-PA' });
let session: Awaited<ReturnType<BrowserContext['storageState']>>;

test.beforeAll(async ({ browser }) => {
	const secret = process.env.E2E_STATEMENTS_SECRET ?? '';
	expect(secret, 'run through e2e/run.sh').not.toBe('');
	const page = await browser.newPage({ locale: 'es-PA' });
	await page.goto('/accounts');
	await page.getByLabel(say('login.email')).fill(process.env.E2E_STATEMENTS_EMAIL ?? '');
	await page.getByLabel(say('login.password')).fill(process.env.E2E_STATEMENTS_PASSWORD ?? '');
	await page.getByLabel(say('login.code')).fill(totp(secret));
	await page.getByRole('button', { name: say('login.title') }).click();
	await expect(page.getByRole('heading', { name: say('accounts.title') })).toBeVisible();
	const make = async (data: object) => {
		const response = await page.request.post('/api/v1/accounts', { data });
		expect(response.ok()).toBe(true);
		return (await response.json()).id as string;
	};
	// «Billetera» sorts first: a statement given to the wrong row would show on it.
	await make({ name: 'Billetera', kind: 'cash', currency: 'USD', namespace: 'billetera' });
	const visa = await make({
		name: 'Visa',
		kind: 'credit_card',
		currency: 'USD',
		namespace: 'visa',
		profile: 'bac-card'
	});
	const imported = await page.request.post(
		`/api/v1/accounts/${visa}/imports?file_name=statement.csv`,
		{ data: card, headers: { 'content-type': 'application/octet-stream' } }
	);
	expect(imported.ok()).toBe(true);
	session = await page.context().storageState();
	await page.close();
});

/** The Accounts page as it is on `day` (local time), with the session, `width` pixels wide. */
async function accountsOn(context: BrowserContext, day: string, width = 1280): Promise<Page> {
	await context.addCookies(session.cookies);
	const page = await context.newPage();
	await page.setViewportSize({ width, height: 844 });
	await page.clock.setFixedTime(new Date(`${day}T20:00:00`));
	await page.goto('/accounts');
	return page;
}

const row = (page: Page, name: string) =>
	page.getByRole('row').filter({ has: page.getByRole('cell', { name, exact: true }) });
/** The row's «Próximo pago» cell, hidden or not. */
const paymentCell = (page: Page, name: string) =>
	row(page, name).locator(`td[data-label="${say('accounts.next_payment')}"]`);

test('before its due date a card shows its next payment, and only the card', async ({
	context
}) => {
	const page = await accountsOn(context, '2026-05-10');
	const payment = row(page, 'Visa').locator('[data-payment]');
	await expect(payment).toHaveAttribute('data-payment', 'next');
	await expect(payment).toContainText(say('accounts.due_on', { date: '19 may 2026' }));
	await expect(payment).toContainText(say('accounts.minimum', { amount: '$25.00' }));
	await expect(payment).toContainText(say('accounts.in_full', { amount: '$115.64' }));
	await expect(payment).toContainText(say('accounts.cut_on', { date: '3 may 2026' }));
	await expect(paymentCell(page, 'Billetera')).toBeEmpty();

	// On a phone, opened there, the cash account's card has no bare «Próximo pago» label, and nothing runs past the
	// screen.
	const phone = await accountsOn(context, '2026-05-10', 390);
	await expect(paymentCell(phone, 'Visa')).toBeVisible();
	await expect(paymentCell(phone, 'Billetera')).toBeHidden();
	expect(await overflow(phone)).toBe(0);
});

test('after its due date the payment reads as gone by, not as the next one', async ({
	context
}) => {
	const page = await accountsOn(context, '2026-05-20');
	const payment = row(page, 'Visa').locator('[data-payment]');
	await expect(payment).toHaveAttribute('data-payment', 'past');
	await expect(payment).toContainText(say('accounts.was_due_on', { date: '19 may 2026' }));
	await expect(payment).not.toContainText(say('accounts.due_on', { date: '19 may 2026' }));
});
