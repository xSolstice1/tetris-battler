-- Checks the accounts migration as each kind of caller. Run against the local database
-- (supabase db start && supabase db reset --local):
--   docker exec -i supabase_db_new-untitled-game psql -U postgres -v ON_ERROR_STOP=1 < supabase/tests/accounts_test.sql
-- Everything runs in one transaction that is rolled back. Prints "accounts tests passed".

begin;

insert into auth.users (id, email, is_anonymous) values
  ('00000000-0000-0000-0000-00000000000a', 'ana@example.com', false),
  ('00000000-0000-0000-0000-00000000000b', 'bo@example.com', false),
  ('00000000-0000-0000-0000-00000000000c', null, true);

create function pg_temp.act(uid text, anon boolean) returns void language plpgsql as $$
begin
  perform set_config('role', 'authenticated', true);
  perform set_config('request.jwt.claims', json_build_object('sub', uid, 'role', 'authenticated', 'is_anonymous', anon)::text, true);
end $$;

create function pg_temp.fails(sql text, why text) returns void language plpgsql as $$
begin
  begin
    execute sql;
  exception when others then
    return;
  end;
  raise exception 'expected failure: %', why;
end $$;

create function pg_temp.check(ok boolean, why text) returns void language plpgsql as $$
begin
  if not coalesce(ok, false) then raise exception 'check failed: %', why; end if;
end $$;

-- Ana (member)
select pg_temp.act('00000000-0000-0000-0000-00000000000a', false);
insert into public.profiles (id, username) values ('00000000-0000-0000-0000-00000000000a', 'Ana_1');
select pg_temp.fails($$insert into public.profiles (id, username) values ('00000000-0000-0000-0000-00000000000b', 'Bo')$$, 'profile for someone else');
select pg_temp.fails($$update public.profiles set username = 'Guest99'$$, 'guest-like username');
insert into public.saves (body) values ('block-brawl-save 1' || chr(10) || 'xp=50');
select pg_temp.check((select count(*) from public.saves) = 1, 'own save visible');
select pg_temp.check(public.submit_score('classic', 2000, 8, 40, 60), 'first classic best');
select pg_temp.fails($$select public.submit_score('classic', 3000, 8, 40, 60)$$, 'throttle');
select pg_temp.fails($$insert into public.scores (user_id, mode, value, lines, pieces, secs) values ('00000000-0000-0000-0000-00000000000a', 'classic', 999999, 1, 1, 1)$$, 'direct score insert');
select pg_temp.fails($$update public.scores set value = 999999$$, 'direct score update');
select public.join_room('ABCD');
select pg_temp.check(private.in_room('ABCD'), 'ana in ABCD');
reset role;

-- Bo (member) can't see Ana's save, rejects implausible runs, ranks below her
select pg_temp.act('00000000-0000-0000-0000-00000000000b', false);
select pg_temp.check((select count(*) from public.saves) = 0, 'cannot read another save');
select pg_temp.fails($$select public.submit_score('classic', 1000, 1, 5, 10)$$, 'no profile yet');
insert into public.profiles (id, username) values ('00000000-0000-0000-0000-00000000000b', 'Bo_2');
select pg_temp.fails($$select public.submit_score('classic', 10000000, 8, 40, 60)$$, 'score over the cap');
select pg_temp.fails($$select public.submit_score('classic', 1000, 30, 40, 60)$$, 'more lines than cells');
reset role;
delete from private.score_throttle;
select pg_temp.act('00000000-0000-0000-0000-00000000000b', false);
select pg_temp.fails($$select public.submit_score('classic', 1000, 8, 4000, 60)$$, 'pieces too fast');
reset role;
delete from private.score_throttle;
select pg_temp.act('00000000-0000-0000-0000-00000000000b', false);
select pg_temp.check(public.submit_score('classic', 1500, 8, 40, 60), 'bo classic best');
select pg_temp.check(public.my_place('classic') = 2, 'bo second');
select pg_temp.check((select array_agg(username order by place) from public.leaderboard('classic')) = array['Ana_1', 'Bo_2'], 'board order');
select pg_temp.check(public.my_place('battler') is null, 'no battler place');
select pg_temp.check((select count(*) from public.room_roster('ABCD')) = 0, 'outsider sees no roster');
select pg_temp.check(not private.in_room('ABCD'), 'bo not in ABCD');
reset role;
delete from private.score_throttle;
select pg_temp.act('00000000-0000-0000-0000-00000000000b', false);
select pg_temp.check(not public.submit_score('classic', 1200, 8, 40, 60), 'worse run is not a best');
select pg_temp.check((select value from public.scores where user_id = '00000000-0000-0000-0000-00000000000b' and mode = 'classic') = 1500, 'best kept');
reset role;

-- Guest: cloud save yes, profile and ranking no, rooms yes (roster shows no username)
select pg_temp.act('00000000-0000-0000-0000-00000000000c', true);
insert into public.saves (body) values ('block-brawl-save 1');
select pg_temp.fails($$insert into public.profiles (id, username) values ('00000000-0000-0000-0000-00000000000c', 'Sneaky')$$, 'guest profile');
select pg_temp.fails($$select public.submit_score('classic', 1000, 8, 40, 60)$$, 'guest score');
select public.join_room('ABCD');
select pg_temp.check((select count(*) from public.room_roster('ABCD')) = 2, 'roster has ana and the guest');
select pg_temp.check((select username from public.room_roster('ABCD') where user_id = '00000000-0000-0000-0000-00000000000a') = 'Ana_1', 'roster name from profile');
select pg_temp.check((select count(*) from public.room_roster('ABCD') where username is null) = 1, 'guest has no username');
select pg_temp.fails($$select public.join_room('abcd')$$, 'bad room code');
select pg_temp.fails($$select * from private.score_throttle$$, 'private table hidden');
select pg_temp.fails($$select * from public.room_members$$, 'room_members hidden');
reset role;

-- Signed out (anon key only): boards readable, nothing else
set local role anon;
select pg_temp.check((select count(*) from public.leaderboard('classic')) = 2, 'anon reads board');
select pg_temp.fails($$select * from public.saves$$, 'anon cannot read saves');
reset role;
select pg_temp.fails($$set local role anon; select public.join_room('ABCD')$$, 'anon cannot join');
reset role;

-- Realtime policies admit room members only
select pg_temp.check(
  (select count(*) from pg_policies where schemaname = 'realtime' and tablename = 'messages' and policyname like 'room members%') = 2,
  'realtime policies exist');

-- Sign-up claims the username from metadata; guests and clashes get no profile
insert into auth.users (id, email, is_anonymous, raw_user_meta_data, encrypted_password) values
  ('00000000-0000-0000-0000-0000000000d1', 'dee@example.com', false, '{"username": "Dee_3"}', extensions.crypt('hunter22!', extensions.gen_salt('bf'))),
  ('00000000-0000-0000-0000-0000000000d2', 'dee2@example.com', false, '{"username": "dee_3"}', extensions.crypt('x', extensions.gen_salt('bf'))),
  ('00000000-0000-0000-0000-0000000000d3', null, true, '{"username": "Ghost"}', null);
select pg_temp.check((select username from public.profiles where id = '00000000-0000-0000-0000-0000000000d1') = 'Dee_3', 'signup claims the name');
select pg_temp.check(not exists (select 1 from public.profiles where id = '00000000-0000-0000-0000-0000000000d2'), 'clash: no profile, signup still ok');
select pg_temp.check(not exists (select 1 from public.profiles where id = '00000000-0000-0000-0000-0000000000d3'), 'guest: no profile');

-- Signed out: name checks and username sign-in
set local role anon;
select pg_temp.check(not public.username_available('DEE_3'), 'taken, any case');
select pg_temp.check(public.username_available('Fresh_9'), 'free');
select pg_temp.check(not public.username_available('guest_1'), 'guest names reserved');
select pg_temp.check(not public.username_available('no spaces'), 'bad format');
select pg_temp.check(public.login_email('dee_3', 'hunter22!') = 'dee@example.com', 'right password gives the email');
select pg_temp.check(public.login_email('dee_3', 'wrong') is null, 'wrong password: null');
select pg_temp.check(public.login_email('nobody_here', 'hunter22!') is null, 'unknown name: null');
select pg_temp.check(public.login_email('Ghost', 'x') is null, 'guests cannot sign in by name');
select public.login_email('dee_3', 'wrong') from generate_series(1, 4);
select pg_temp.fails($$select public.login_email('dee_3', 'hunter22!')$$, 'locked after 5 wrong guesses');
select pg_temp.fails($$select * from private.login_attempts$$, 'attempts hidden');
reset role;

do $$ begin raise notice 'accounts tests passed'; end $$;
rollback;
