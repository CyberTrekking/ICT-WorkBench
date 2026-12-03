use ictwb_spike_uniffi::{checksum, generate_demands};

fn main() {
    for count in [3u32, 200] {
        let items = generate_demands(count);
        let bytes = serde_json::to_vec(&items).unwrap().len();
        println!("count={count} bytes={bytes} checksum={}", checksum(items));
    }
}
