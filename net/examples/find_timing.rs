use std::time::Instant;

fn main() {
    let name = std::env::args().nth(1).unwrap();
    let start = Instant::now();
    let found = pombo_correio_net::discovery::find(&name, 53318, None);
    println!("find: {} ms, {:?}", start.elapsed().as_millis(), found.map(|f| f.0));
}
