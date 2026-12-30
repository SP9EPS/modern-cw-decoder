//! Adapter from the capture ring to the engine's audio source.

use cw_engine::AudioSource;

/// Reads mono samples from the consumer side of the capture ring.
pub struct RingSource(pub rtrb::Consumer<f32>);

impl AudioSource for RingSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let n = self.0.slots().min(buf.len());
        let mut done = 0;
        while done < n {
            match self.0.pop() {
                Ok(s) => {
                    buf[done] = s;
                    done += 1;
                }
                Err(_) => break,
            }
        }
        done
    }

    fn is_finished(&self) -> bool {
        false
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_is_available() {
        let (mut p, c) = rtrb::RingBuffer::<f32>::new(16);
        for i in 0..5 {
            p.push(i as f32).unwrap();
        }
        let mut src = RingSource(c);
        let mut buf = [0.0f32; 8];
        assert_eq!(src.read(&mut buf), 5);
        assert!((buf[4] - 4.0).abs() < 1e-9);
        assert_eq!(src.read(&mut buf), 0);
        assert!(!src.is_finished());
    }

    #[test]
    fn respects_buffer_length() {
        let (mut p, c) = rtrb::RingBuffer::<f32>::new(16);
        for _ in 0..10 {
            p.push(1.0).unwrap();
        }
        let mut src = RingSource(c);
        let mut buf = [0.0f32; 4];
        assert_eq!(src.read(&mut buf), 4);
        assert_eq!(src.read(&mut buf), 4);
        assert_eq!(src.read(&mut buf), 2);
    }
}
