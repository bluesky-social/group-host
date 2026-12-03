<script lang="ts">
  /**
   * A word set apart beside what it is about: a role someone holds. `tone`
   * says what it means, when it means more: `attention` to look twice,
   * `danger` to stop, `quiet` for what is not there.
   */
  let { text, tone }: { text: string; tone?: 'attention' | 'danger' | 'quiet' } = $props();
</script>

<span class={['tag', tone]}>{text}</span>
