-- What each card statement says besides its movements: when it was cut, the payments due and the balances. Amounts
-- are kept as the statement prints them, so what is owed is positive and a credit in the holder's favour negative,
-- the opposite of the ledger's sign for the card's account. One row per account and cut date; a later file never
-- overwrites one.
create table card_statements (
    id uuid primary key default gen_random_uuid(),
    household_id uuid not null,
    account_id uuid not null,
    cut_on date not null,
    number text check (number <> ''),
    minimum_minor bigint check (minimum_minor >= 0),
    minimum_due_on date,
    cash_minor bigint check (cash_minor >= 0),
    cash_due_on date,
    previous_balance_minor bigint,
    closing_balance_minor bigint,
    currency char(3) not null check (currency ~ '^[A-Z]{3}$'),
    -- The import whose file it was read from.
    import_batch_id uuid not null,
    foreign key (account_id, household_id) references accounts (id, household_id),
    foreign key (import_batch_id, household_id) references import_batches (id, household_id),
    unique (account_id, cut_on)
);
