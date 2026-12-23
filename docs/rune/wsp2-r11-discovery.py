"""Resolve guarded R11 libtest listings to exact disjoint lanes. No execution.

From the admitted candidate root, pass --corrected for K (historical --integrity I, default R),
studio|lib, the saved --list stdout,
and the same binary's --ignored --list stdout. Keep output local. A successful
selection proves neither build provenance nor test success.
"""

import argparse
from pathlib import Path
import re
import subprocess


S = '5804d1973c7de7504c5e8b3ac64ac98c86ad8da5'
R = 'db0d2fe7593973694ee523a9707296ea6106b804'
TRIPLE = [R, 'a3e4d1161e78dc0677d163ca49cfea6582018343',
          '6114c69e1c82ef286e756bf595c30e7880e6f968']
INTEGRITY = ['96b6ee2aa8e085f9888b3112ab7ec60e5dfe087e',
             '3541b73405f57b1b078f9e6cdd566251b4b8fcde',
             'd003a7cf24edc49162708f819c77e8abd1476941']
CORRECTED = ['543e6752990b2117de96262982efbd3caba28a77',
             'b0af813bd2237cf1ef615465ff774863aee6c611',
             '4516ff443ce5a86368368b2085a77cdef9748e4b']
CONTROLS = {
    'studio': '''session::strings_pending_tests:: session::recovery_flow::
    held_page_key_repeat_commits_one_history_entry send_level_page_keys_step_the_value_with_one_commit
    midi_take_records_commits_and_undoes_once late_stop_and_cancel_cannot_erase_a_take_waiting_for_retry
    changing_instrument_mid_take_does_not_redirect_monitor_or_recording
    previous_midi_stop_and_decisions_cannot_follow_a_retake
    undo_redo_walk_committed_states decline_and_refused_apply_preserve_the_full_draft_and_print_guard
    failed_commit_can_be_retried_or_explicitly_discarded
    refused_curved_punch_survives_finish_until_explicit_discard
    undo_redo_of_pattern_does_not_reauthorize_a_dirty_rebased_draft'''.split(),
    'lib': ['stop_then_commit_pins_the_start_and_is_one_edit'],
}
LAYOUT = ('approved_exit_persists_the_last_layout_change',
          'dirty_close_save_as_completes_and_continues',
          'appearance_survives_project_open_and_new',
          'relocation_replaces_stale_recent_entry')
STUDIO = '''session::path_entry::save_as_tests session::r10_modal::
welcome::tests::recovery_modal_ notes::midi_paths:: mounted_export_ctrl_a
portal_free_paths_publish_audio grain_panel:: compose_piano_roll_edits_the_new_strings_score
mounted_native_part_status_print rune_add_play_apply_print_and_restore compact_strings_
menu_mnemonics_add_strings commands::create_in_place:: r10_pan_ group_mix_ send_picker_
mounted_send_strip_edits_undo_redo_and_reopen mounted_pad_fader key_badge_source_picker_
strings_retained_ mounted_open_clicks_through_unavailable_portal'''.split()


def git(*args):
    return subprocess.check_output(['git', *args], text=True)


def guard(triple=TRIPLE):
    if (git('rev-parse', 'HEAD', 'HEAD^{tree}', 'HEAD^').split() != triple
            or git('status', '--porcelain', '-uno').strip()):
        raise ValueError('Wrong R11 checkout or tracked changes')


def delta(unit, triple=TRIPLE):
    # Enumerate the new declarations at this pin only. No test count is
    # inferred from the size of a regression filter or from a prior build.
    root = 'experimental/rune/src/' + ('studio' if unit == 'studio' else 'controller')
    regex = re.compile(r'#\[test\]\s*(#\[ignore[^\n]*\]\s*)?fn (\w+)\(')
    added = {}
    pin = triple[0]
    for path in git('diff', '--name-only', S, pin, '--', root).splitlines():
        new = regex.findall(git('show', pin + ':' + path))
        old = {name for _, name in regex.findall(git('show', S + ':' + path))} \
            if git('ls-tree', S, '--', path) else set()
        for ignore, name in new:
            if name not in old:
                if name in added:
                    raise ValueError('Ambiguous declaration: ' + name)
                added[name] = bool(ignore)
    count = {R: 32, INTEGRITY[0]: 45, CORRECTED[0]: 46}[pin]
    expected = (count, 3) if unit == 'studio' else (2, 1)
    if (len(added), sum(added.values())) != expected:
        raise ValueError('Unexpected declaration inventory')
    return added


def listing(text):
    names = re.findall(r'^([A-Za-z0-9_:]+): test$', text, re.M)
    summary = re.findall(r'^(\d+) tests?, \d+ benchmarks?$', text, re.M)
    if not names or len(names) != len(set(names)) or summary != [str(len(names))]:
        raise ValueError('Empty, duplicate or incomplete test listing')
    return set(names)


def select(unit, all_names, ignored, added, integrity=False):
    if not ignored <= all_names:
        raise ValueError('Ignored list does not belong to full inventory')
    lanes = {}
    for leaf, optional in added.items():
        hits = [n for n in all_names if n.split('::')[-1] == leaf]
        if len(hits) != 1 or (hits[0] in ignored) != optional:
            raise ValueError('Missing, ambiguous or wrong ignore status: ' + leaf)
        lane = 'fixture' if unit == 'studio' else 'lifecycle'
        lanes[hits[0]] = lane if optional else 'ordinary'
    if unit == 'studio':
        for leaf in LAYOUT:
            name = 'session::tests::' + leaf
            if name not in all_names - ignored:
                raise ValueError('Missing layout exact: ' + name)
            lanes[name] = 'ordinary'
        for selector in STUDIO:
            hits = [n for n in all_names - ignored if selector in n]
            if not hits:
                raise ValueError('Zero ordinary discovery: ' + selector)
            for name in hits:
                lanes[name] = 'ordinary'
    if integrity:
        for selector in CONTROLS[unit]:
            group = selector.endswith('::')
            hits = [n for n in all_names - ignored
                    if (n.startswith(selector) if group else n.split('::')[-1] == selector)]
            expected = {'session::strings_pending_tests::': 8, 'session::recovery_flow::': 2}
            if len(hits) != expected.get(selector, 1):
                raise ValueError('Incorrect control discovery: ' + selector)
            for name in hits:
                lanes[name] = 'ordinary'
    return lanes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument('--integrity', action='store_const', dest='triple', const=INTEGRITY)
    source.add_argument('--corrected', action='store_const', dest='triple', const=CORRECTED)
    parser.set_defaults(triple=TRIPLE)
    parser.add_argument('unit', choices=['studio', 'lib'])
    parser.add_argument('all', type=Path)
    parser.add_argument('ignored', type=Path)
    args = parser.parse_args()
    guard(args.triple)
    try:
        lanes = select(args.unit, listing(args.all.read_text(encoding='utf-8')),
                       listing(args.ignored.read_text(encoding='utf-8')),
                       delta(args.unit, args.triple), args.triple != TRIPLE)
    finally:
        guard(args.triple)
    for name, lane in sorted(lanes.items()):
        print(lane, name, sep='\t')


if __name__ == '__main__':
    main()
