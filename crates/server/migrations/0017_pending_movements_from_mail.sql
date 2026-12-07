-- Bank mail becomes money. A purchase alert is the bank's authorization: it becomes a pending movement with the moment
-- it was authorized, and the statement line that books it later confirms the same movement, which keeps whatever
-- category and payee it was given meanwhile (pending and booked, as in ISO 20022 and Open Banking: a pending entry is
-- replaced by the booked one).

-- What reading each kept message gave: when it was read, the outcome, and a short note for people.
alter table inbound_mail
    add column processed_at timestamptz,
    add column outcome text check (outcome in ('alert', 'statement', 'not_bank', 'refused', 'no_account', 'declined',
                                               'unreadable')),
    add column detail text check (length(detail) <= 500),
    add constraint inbound_mail_processed check ((processed_at is null) = (outcome is null));
create unique index inbound_mail_id_household on inbound_mail (id, household_id);

-- A leg is booked (from a statement or file) unless an alert made it and no statement line has confirmed it yet.
alter table legs
    add column status text not null default 'booked' check (status in ('pending', 'booked')),
    add column authorized_at timestamptz,
    add column source_mail_id uuid,
    add constraint legs_source_mail foreign key (source_mail_id, household_id)
        references inbound_mail (id, household_id) on delete set null (source_mail_id);
create index legs_pending on legs (account_id, posted_on) where status = 'pending';
-- An alert gives its movement once, however many times it is read.
create unique index legs_one_per_mail on legs (source_mail_id) where source_mail_id is not null;

-- The last four digits of the cards and account numbers the bank prints for this account, learned from its
-- statements: mail about one of them belongs here.
alter table accounts
    add column last4 text[] not null default '{}'
        check (array_to_string(last4, ',') ~ '^([0-9]{4}(,[0-9]{4})*)?$');

-- How many of an import's lines confirmed a pending movement instead of adding one.
alter table import_batches add column confirmed integer check (confirmed >= 0);
