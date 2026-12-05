//! List the MIDI input and output ports (port names differ per system).
//! `cargo run -p midi --example ports`

fn main() {
    println!("Inputs:");
    for n in midi::list_inputs() {
        println!("  {n}");
    }
    println!("Outputs:");
    for n in midi::list_outputs() {
        println!("  {n}");
    }
}
