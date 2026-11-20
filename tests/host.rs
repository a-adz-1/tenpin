//! Hosts a fresh Tenpin over CLAP, the way a DAW does, to check what it plays.

use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::events::*;
use clap_sys::factory::plugin_factory::{clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID};
use clap_sys::fixedpoint::CLAP_BEATTIME_FACTOR;
use clap_sys::host::clap_host;
use clap_sys::plugin::clap_plugin;
use clap_sys::process::clap_process;
use clap_sys::version::CLAP_VERSION;
use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};

const RATE: f64 = 48000.0;
const BLOCK: u32 = 512;

unsafe extern "C" fn no_extension(_: *const clap_host, _: *const c_char) -> *const c_void {
    null()
}
unsafe extern "C" fn no_op(_: *const clap_host) {}

unsafe fn notes_of<'a>(list: *const clap_input_events) -> &'a Vec<clap_event_note> {
    &*((*list).ctx as *const Vec<clap_event_note>)
}
unsafe extern "C" fn events_len(list: *const clap_input_events) -> u32 {
    notes_of(list).len() as u32
}
unsafe extern "C" fn event_at(list: *const clap_input_events, i: u32) -> *const clap_event_header {
    &notes_of(list)[i as usize].header
}
unsafe extern "C" fn drop_event(_: *const clap_output_events, _: *const clap_event_header) -> bool {
    true
}

fn note_on(key: i16, time: u32) -> clap_event_note {
    clap_event_note {
        header: clap_event_header {
            size: std::mem::size_of::<clap_event_note>() as u32,
            time,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_NOTE_ON,
            flags: 0,
        },
        note_id: -1,
        port_index: 0,
        channel: 0,
        key,
        velocity: 1.0,
    }
}

/// Plays `blocks` blocks of a fresh instance with the host transport running at 120 BPM from
/// the song start, sending `notes(block)` each block. Returns the loudest sample of each block.
fn render(blocks: usize, notes: impl Fn(usize) -> Vec<clap_event_note>) -> Vec<f32> {
    let host = clap_host {
        clap_version: CLAP_VERSION,
        host_data: null_mut(),
        name: c"test".as_ptr(),
        vendor: c"test".as_ptr(),
        url: c"".as_ptr(),
        version: c"1".as_ptr(),
        get_extension: Some(no_extension),
        request_restart: Some(no_op),
        request_process: Some(no_op),
        request_callback: Some(no_op),
    };
    let mut peaks = Vec::new();
    unsafe {
        let entry = &tenpin::clap_entry;
        assert!(entry.init.unwrap()(c"".as_ptr()));
        let factory = entry.get_factory.unwrap()(CLAP_PLUGIN_FACTORY_ID.as_ptr())
            as *const clap_plugin_factory;
        let desc = (*factory).get_plugin_descriptor.unwrap()(factory, 0);
        let plugin: *const clap_plugin =
            (*factory).create_plugin.unwrap()(factory, &host, (*desc).id);
        let p = &*plugin;
        assert!(p.init.unwrap()(plugin));
        assert!(p.activate.unwrap()(plugin, RATE, 1, BLOCK));
        assert!(p.start_processing.unwrap()(plugin));

        let mut left = vec![0.0f32; BLOCK as usize];
        let mut right = vec![0.0f32; BLOCK as usize];
        for b in 0..blocks {
            let beats = b as f64 * BLOCK as f64 / RATE * 2.0;
            let transport = clap_event_transport {
                header: clap_event_header {
                    size: std::mem::size_of::<clap_event_transport>() as u32,
                    time: 0,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: CLAP_EVENT_TRANSPORT,
                    flags: 0,
                },
                flags: CLAP_TRANSPORT_HAS_TEMPO
                    | CLAP_TRANSPORT_HAS_BEATS_TIMELINE
                    | CLAP_TRANSPORT_IS_PLAYING,
                song_pos_beats: (beats * CLAP_BEATTIME_FACTOR as f64) as i64,
                song_pos_seconds: 0,
                tempo: 120.0,
                tempo_inc: 0.0,
                loop_start_beats: 0,
                loop_end_beats: 0,
                loop_start_seconds: 0,
                loop_end_seconds: 0,
                bar_start: 0,
                bar_number: 0,
                tsig_num: 4,
                tsig_denom: 4,
            };
            let events = notes(b);
            let in_events = clap_input_events {
                ctx: &events as *const _ as *mut c_void,
                size: Some(events_len),
                get: Some(event_at),
            };
            let out_events = clap_output_events {
                ctx: null_mut(),
                try_push: Some(drop_event),
            };
            let mut data = [left.as_mut_ptr(), right.as_mut_ptr()];
            let mut out = clap_audio_buffer {
                data32: data.as_mut_ptr(),
                data64: null_mut(),
                channel_count: 2,
                latency: 0,
                constant_mask: 0,
            };
            let process = clap_process {
                steady_time: (b as u32 * BLOCK) as i64,
                frames_count: BLOCK,
                transport: &transport,
                audio_inputs: null(),
                audio_outputs: &mut out,
                audio_inputs_count: 0,
                audio_outputs_count: 1,
                in_events: &in_events,
                out_events: &out_events,
            };
            p.process.unwrap()(plugin, &process);
            peaks.push(left.iter().chain(&right).fold(0.0f32, |m, s| m.max(s.abs())));
        }

        p.stop_processing.unwrap()(plugin);
        p.deactivate.unwrap()(plugin);
        p.destroy.unwrap()(plugin);
        entry.deinit.unwrap()();
    }
    peaks
}

#[test]
fn a_fresh_instance_is_silent_while_the_host_plays() {
    // Two bars at 120 BPM.
    let peaks = render(375, |_| vec![]);
    assert!(peaks.iter().all(|&p| p == 0.0), "loudest {:?}", peaks.iter().cloned().fold(0.0, f32::max));
}

#[test]
fn a_fresh_instance_plays_midi_notes_36_to_45() {
    for key in 36..46 {
        let peaks = render(4, |b| if b == 1 { vec![note_on(key, 100)] } else { vec![] });
        assert_eq!(peaks[0], 0.0, "note {key}");
        assert!(peaks[1] > 0.01, "note {key} gave {}", peaks[1]);
    }
}
