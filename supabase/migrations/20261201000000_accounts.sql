-- Accounts for Block Brawl.
--
-- Everyone who plays online has an auth user: guests are anonymous users (signed in
-- automatically), members have an email (password or magic link). A guest who signs up
-- keeps the same user id, so their progress carries over.
--
--   profiles      members only: the public username. Guests have none.
--   saves         everyone: the save text (src/save.rs), owner only.
--   scores        members only: each player's best per leaderboard mode, written only by
--                 submit_score() (plausibility checks, throttle). Guests never rank.
--   room_members  who has joined which room code. Private Realtime channels
--                 (block-brawl-<CODE>) only admit room members, and room_roster() maps
--                 the ids present to usernames, so names in rooms come from the server.
--
-- Ranked play (MMR) is planned: ratings belong in their own table keyed by user id,
-- fed by server-checked match results, not in profiles or scores.

create schema if not exists private;
revoke all on schema private from public, anon, authenticated;

-- True when the caller is a guest (anonymous), or not signed in at all.
create function private.is_guest() returns boolean
language sql stable security definer set search_path = ''
as $$
  select auth.uid() is null or coalesce((auth.jwt() ->> 'is_anonymous')::boolean, true)
$$;

-- ---------------------------------------------------------------------------------------
-- Profiles

create table public.profiles (
  id uuid primary key references auth.users (id) on delete cascade,
  username text not null
    check (username ~ '^[A-Za-z0-9_]{3,16}$' and lower(username) not like 'guest%'),
  created_at timestamptz not null default now()
);
create unique index profiles_username_key on public.profiles (lower(username));

alter table public.profiles enable row level security;

create policy "profiles are public"
  on public.profiles for select to anon, authenticated
  using (true);

create policy "members create their own profile"
  on public.profiles for insert to authenticated
  with check ((select auth.uid()) = id and not (select private.is_guest()));

create policy "members rename themselves"
  on public.profiles for update to authenticated
  using ((select auth.uid()) = id)
  with check ((select auth.uid()) = id and not (select private.is_guest()));

revoke all on public.profiles from anon, authenticated;
grant select on public.profiles to anon, authenticated;
grant insert (id, username), update (username) on public.profiles to authenticated;

-- ---------------------------------------------------------------------------------------
-- Cloud saves

create table public.saves (
  user_id uuid primary key default auth.uid() references auth.users (id) on delete cascade,
  body text not null check (octet_length(body) <= 65536),
  updated_at timestamptz not null default now()
);

alter table public.saves enable row level security;

create policy "players read their save"
  on public.saves for select to authenticated
  using ((select auth.uid()) = user_id);

create policy "players create their save"
  on public.saves for insert to authenticated
  with check ((select auth.uid()) = user_id);

create policy "players update their save"
  on public.saves for update to authenticated
  using ((select auth.uid()) = user_id)
  with check ((select auth.uid()) = user_id);

create policy "players delete their save"
  on public.saves for delete to authenticated
  using ((select auth.uid()) = user_id);

revoke all on public.saves from anon, authenticated;
grant select, insert, update, delete on public.saves to authenticated;

-- ---------------------------------------------------------------------------------------
-- Leaderboards

create table public.scores (
  user_id uuid not null references public.profiles (id) on delete cascade,
  mode text not null check (mode in ('classic', 'battler')),
  -- Classic: points. Battler: monsters defeated.
  value bigint not null check (value > 0),
  lines integer not null check (lines >= 0),
  pieces integer not null check (pieces >= 0),
  secs real not null check (secs > 0),
  achieved_at timestamptz not null default now(),
  primary key (user_id, mode)
);
create index scores_board on public.scores (mode, value desc, achieved_at);

alter table public.scores enable row level security;

-- Readable by all; nobody writes directly (no insert/update policies): submit_score() does.
create policy "scores are public"
  on public.scores for select to anon, authenticated
  using (true);

revoke all on public.scores from anon, authenticated;
grant select on public.scores to anon, authenticated;

create table private.score_throttle (
  user_id uuid primary key references auth.users (id) on delete cascade,
  at timestamptz not null
);

-- Books a finished run on the caller's leaderboard entry if it beats their best.
-- Returns true for a new personal best. Raises for guests, players without a username,
-- submissions too close together, and runs that the game's scoring could not produce.
-- These checks stop casual cheating only: the client reports its own run.
create function public.submit_score(p_mode text, p_value bigint, p_lines integer, p_pieces integer, p_secs real)
returns boolean
language plpgsql volatile security definer set search_path = ''
as $$
declare
  uid uuid := auth.uid();
  level bigint;
  cap bigint;
begin
  if private.is_guest() then
    raise exception 'guests are not ranked: sign up to submit scores' using errcode = '42501';
  end if;
  if not exists (select 1 from public.profiles where id = uid) then
    raise exception 'pick a username before submitting scores' using errcode = '42501';
  end if;

  insert into private.score_throttle as t (user_id, at) values (uid, now())
  on conflict (user_id) do update set at = now() where t.at < now() - interval '5 seconds';
  if not found then
    raise exception 'too many submissions: wait a few seconds' using errcode = '54000';
  end if;

  -- Shape: a real run places pieces at human (or at least bot) speed.
  if p_value is null or p_value <= 0 or p_lines is null or p_lines < 0 or p_pieces is null
     or p_pieces < 10 or p_secs is null or not (p_secs > 0) or p_secs > 86400
     or p_pieces > p_secs * 20 + 5 then
    raise exception 'implausible run' using errcode = '22023';
  end if;

  if p_mode = 'classic' then
    -- No garbage in Classic: every cleared line is 10 cells of 4-cell pieces.
    if p_lines * 10 > p_pieces * 4 then
      raise exception 'implausible run' using errcode = '22023';
    end if;
    -- src/game.rs: level = lines / 10 + 1; per piece at most 80 drop points and a 400 x
    -- level T-spin; per cleared line at most a back-to-back T-spin triple's share
    -- (2400 x level) plus the combo bonus (50 x combo x level, combo below lines).
    level := p_lines / 10 + 1;
    cap := p_pieces::bigint * (80 + 400 * level) + p_lines::bigint * (2400 + 50 * p_lines::bigint) * level;
    if p_value > cap then
      raise exception 'implausible run' using errcode = '22023';
    end if;
  elsif p_mode = 'battler' then
    if p_value > p_pieces / 3 + 1 then
      raise exception 'implausible run' using errcode = '22023';
    end if;
  else
    raise exception 'unknown mode %', p_mode using errcode = '22023';
  end if;

  insert into public.scores as s (user_id, mode, value, lines, pieces, secs, achieved_at)
  values (uid, p_mode, p_value, p_lines, p_pieces, p_secs, now())
  on conflict (user_id, mode) do update
    set value = excluded.value, lines = excluded.lines, pieces = excluded.pieces,
        secs = excluded.secs, achieved_at = excluded.achieved_at
    where excluded.value > s.value;
  return found;
end;
$$;

revoke all on function public.submit_score(text, bigint, integer, integer, real) from public, anon;
grant execute on function public.submit_score(text, bigint, integer, integer, real) to authenticated;

-- The top of a board (ties: whoever got there first), up to 100 rows.
create function public.leaderboard(p_mode text, p_limit integer default 50)
returns table (place bigint, user_id uuid, username text, value bigint, lines integer, pieces integer, secs real, achieved_at timestamptz)
language sql stable security invoker set search_path = ''
as $$
  select rank() over (order by s.value desc, s.achieved_at), s.user_id, p.username, s.value,
         s.lines, s.pieces, s.secs, s.achieved_at
  from public.scores s
  join public.profiles p on p.id = s.user_id
  where s.mode = p_mode
  order by s.value desc, s.achieved_at
  limit least(greatest(coalesce(p_limit, 50), 1), 100)
$$;

revoke all on function public.leaderboard(text, integer) from public;
grant execute on function public.leaderboard(text, integer) to anon, authenticated;

-- The caller's place on a board (null when they have no entry).
create function public.my_place(p_mode text)
returns bigint
language sql stable security invoker set search_path = ''
as $$
  select 1 + (
    select count(*) from public.scores s
    where s.mode = p_mode
      and (s.value > me.value or (s.value = me.value and s.achieved_at < me.achieved_at))
  )
  from public.scores me
  where me.user_id = auth.uid() and me.mode = p_mode
$$;

revoke all on function public.my_place(text) from public, anon;
grant execute on function public.my_place(text) to authenticated;

-- ---------------------------------------------------------------------------------------
-- Rooms

create table public.room_members (
  room text not null check (room ~ '^[A-Z]{4}$'),
  user_id uuid not null references auth.users (id) on delete cascade,
  joined_at timestamptz not null default now(),
  primary key (room, user_id)
);
create index room_members_joined on public.room_members (joined_at);

-- No policies or grants: only the functions below touch it.
alter table public.room_members enable row level security;
revoke all on public.room_members from anon, authenticated;

create function private.in_room(p_room text) returns boolean
language sql stable security definer set search_path = ''
as $$
  select exists (select 1 from public.room_members where room = p_room and user_id = auth.uid())
$$;

-- Records the caller as in the room (rooms are codes reused over time, so stale
-- memberships older than a day are cleared on the way).
create function public.join_room(p_room text)
returns void
language plpgsql volatile security definer set search_path = ''
as $$
begin
  if auth.uid() is null then
    raise exception 'sign in (or play as a guest) to join rooms' using errcode = '42501';
  end if;
  if p_room is null or p_room !~ '^[A-Z]{4}$' then
    raise exception 'bad room code' using errcode = '22023';
  end if;
  delete from public.room_members where joined_at < now() - interval '1 day';
  insert into public.room_members (room, user_id) values (p_room, auth.uid())
  on conflict (room, user_id) do update set joined_at = now();
end;
$$;

revoke all on function public.join_room(text) from public, anon;
grant execute on function public.join_room(text) to authenticated;

-- Who has joined the room (only for those in it): ids, and usernames (null: a guest).
create function public.room_roster(p_room text)
returns table (user_id uuid, username text)
language sql stable security definer set search_path = ''
as $$
  select m.user_id, p.username
  from public.room_members m
  left join public.profiles p on p.id = m.user_id
  where m.room = p_room and private.in_room(p_room)
$$;

revoke all on function public.room_roster(text) from public, anon;
grant execute on function public.room_roster(text) to authenticated;

-- Policies call these as the signed-in role.
grant usage on schema private to authenticated;
revoke all on function private.is_guest() from public;
revoke all on function private.in_room(text) from public;
grant execute on function private.is_guest() to authenticated;
grant execute on function private.in_room(text) to authenticated;

-- Private Realtime channels: only room members hear or speak in block-brawl-<CODE>.
create policy "room members hear the room"
  on realtime.messages for select to authenticated
  using (
    realtime.messages.extension in ('broadcast', 'presence')
    and (select realtime.topic()) like 'block-brawl-%'
    and (select private.in_room(substr((select realtime.topic()), 13)))
  );

create policy "room members speak in the room"
  on realtime.messages for insert to authenticated
  with check (
    realtime.messages.extension in ('broadcast', 'presence')
    and (select realtime.topic()) like 'block-brawl-%'
    and (select private.in_room(substr((select realtime.topic()), 13)))
  );
